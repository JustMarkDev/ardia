use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::{Rc, Weak};
use std::time::{Duration, Instant};

use ardia_state::TabId;
use ardia_state::windows::Popover;
use gpui::{AnyElement, Bounds, IntoElement, Pixels, Point, Styled, Window, canvas};

use crate::msg::MenuTarget;
use crate::window::chrome::Chrome;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Holders {
    pub menu: bool,
    pub rename: bool,
    pub icon_picker: bool,
    pub downloads: bool,
    pub popover: bool,
    pub panel: bool,
    pub find: bool,
    pub history_menu: bool,
    pub extension_popup: bool,
}

impl Holders {
    pub fn hold_hover(&self) -> bool {
        self.menu
            || self.rename
            || self.icon_picker
            || self.downloads
            || self.popover
            || self.panel
            || self.find
            || self.history_menu
            || self.extension_popup
    }
}

pub const PEEK_ARRIVAL: Duration = crate::primitives::tokens::duration::LONG;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Slides {
    pub dock_until: Option<Instant>,
    pub peek_leaving_until: Option<Instant>,
    pub peek_arrived_at: Option<Instant>,
}

impl Slides {
    pub fn sliding(&self, now: Instant) -> bool {
        self.dock_until.is_some_and(|until| now < until)
            || self.peek_leaving_until.is_some_and(|until| now < until)
            || self
                .peek_arrived_at
                .is_some_and(|at| now.saturating_duration_since(at) < PEEK_ARRIVAL)
    }
}

#[derive(Clone, Debug, Default)]
struct FieldBounds {
    sidebar: Option<Bounds<Pixels>>,
    sidebar_actions: Option<Bounds<Pixels>>,
    toolbar: HashMap<TabId, Bounds<Pixels>>,
    single_site_toolbar: Option<(TabId, Bounds<Pixels>)>,
    site_sidebar: Option<Bounds<Pixels>>,
    toolbar_triggers: HashMap<(TabId, &'static str), MeasuredTrigger>,
}

#[derive(Clone, Debug)]
struct MeasuredTrigger {
    bounds: Bounds<Pixels>,
    rendered: Weak<Cell<Option<Bounds<Pixels>>>>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ToolbarPopoverAnchor {
    pub trigger: &'static str,
    pub fallback: Bounds<Pixels>,
}

impl ToolbarPopoverAnchor {
    pub fn bounds(self, window: &str, tab: &TabId) -> Bounds<Pixels> {
        FIELD_BOUNDS
            .with(|map| {
                let map = map.borrow();
                let triggers = &map.get(window)?.toolbar_triggers;
                let original = triggers.get(&(tab.clone(), self.trigger));
                original
                    .filter(|trigger| trigger.rendered.strong_count() > 0)
                    .or_else(|| {
                        [
                            "toolbar-pane-split",
                            "pane-handle-split",
                            "toolbar-navigation",
                        ]
                        .into_iter()
                        .filter_map(|id| triggers.get(&(tab.clone(), id)))
                        .find(|trigger| trigger.rendered.strong_count() > 0)
                    })
                    .or(original)
                    .map(|trigger| trigger.bounds)
            })
            .unwrap_or(self.fallback)
    }
}

pub fn other_toolbar_popover_bounds(window: &str, active: &TabId) -> Vec<Bounds<Pixels>> {
    FIELD_BOUNDS.with(|map| {
        let map = map.borrow();
        let Some(fields) = map.get(window) else {
            return Vec::new();
        };
        fields
            .toolbar_triggers
            .iter()
            .filter(|((tab, id), _)| {
                tab != active
                    && matches!(
                        *id,
                        "url-site-controls"
                            | "url-capture"
                            | "url-lock"
                            | "toolbar-pane-split"
                            | "pane-handle-split"
                            | "toolbar-navigation"
                    )
            })
            .filter_map(|(_, trigger)| {
                (trigger.rendered.strong_count() > 0).then_some(trigger.bounds)
            })
            .collect()
    })
}

#[derive(Clone)]
pub(crate) struct ToolbarPopoverTrigger {
    window: String,
    tab: TabId,
    id: &'static str,
    bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    tracks_open_popover: bool,
}

impl ToolbarPopoverTrigger {
    pub(crate) fn new(c: &Chrome, tab: &TabId, id: &'static str) -> Self {
        Self {
            window: c.window.id.as_str().to_owned(),
            tab: tab.clone(),
            id,
            bounds: Rc::new(Cell::new(None)),
            tracks_open_popover: matches!(
                c.window.chrome.popover,
                Some(Popover::SiteControls | Popover::BlockedPopups | Popover::Zoom)
            ),
        }
    }

    pub(crate) fn measure(&self, bounds: Bounds<Pixels>, window: &Window) {
        let changed = FIELD_BOUNDS.with(|map| {
            let mut map = map.borrow_mut();
            let triggers = &mut map.entry(self.window.clone()).or_default().toolbar_triggers;
            triggers
                .insert(
                    (self.tab.clone(), self.id),
                    MeasuredTrigger {
                        bounds,
                        rendered: Rc::downgrade(&self.bounds),
                    },
                )
                .map(|previous| previous.bounds)
                != Some(bounds)
        });
        self.bounds.set(Some(bounds));
        if changed && self.tracks_open_popover {
            window.request_animation_frame();
        }
    }

    pub(crate) fn anchor(&self, point: Point<Pixels>) -> ToolbarPopoverAnchor {
        ToolbarPopoverAnchor {
            trigger: self.id,
            fallback: self
                .bounds
                .get()
                .unwrap_or_else(|| Bounds::new(point, gpui::Size::default())),
        }
    }
}

crate::window::forget::window_state! {
    static SLIDES: HashMap<String, Slides>;
    static HELD: HashMap<String, bool>;
    static FIELD_BOUNDS: HashMap<String, FieldBounds>;
}

thread_local! {
    static NATIVE_MENUS: Cell<usize> = const { Cell::new(0) };
    static NATIVE_MENU_WINDOWS: RefCell<HashMap<gpui::WindowId, usize>> =
        RefCell::new(HashMap::new());
}

pub fn record_sidebar_field(window: &str, bounds: Bounds<Pixels>) {
    FIELD_BOUNDS.with(|map| {
        map.borrow_mut()
            .entry(window.to_owned())
            .or_default()
            .sidebar = Some(bounds);
    });
}

pub fn record_sidebar_field_actions(window: &str, bounds: Bounds<Pixels>) {
    FIELD_BOUNDS.with(|map| {
        map.borrow_mut()
            .entry(window.to_owned())
            .or_default()
            .sidebar_actions = Some(bounds);
    });
}

pub fn record_toolbar_field(window: &str, tab: TabId, bounds: Bounds<Pixels>) {
    FIELD_BOUNDS.with(|map| {
        map.borrow_mut()
            .entry(window.to_owned())
            .or_default()
            .toolbar
            .insert(tab, bounds);
    });
}

pub fn clear_sidebar_field(window: &str) {
    FIELD_BOUNDS.with(|map| {
        if let Some(entry) = map.borrow_mut().get_mut(window) {
            entry.sidebar = None;
            entry.sidebar_actions = None;
        }
    });
}

pub fn clear_sidebar_field_actions(window: &str) {
    FIELD_BOUNDS.with(|map| {
        if let Some(entry) = map.borrow_mut().get_mut(window) {
            entry.sidebar_actions = None;
        }
    });
}

pub fn clear_toolbar_field(window: &str) {
    FIELD_BOUNDS.with(|map| {
        if let Some(entry) = map.borrow_mut().get_mut(window) {
            entry.toolbar.clear();
            entry.single_site_toolbar = None;
        }
    });
}

pub fn retain_toolbar_fields(window: &str, keep: impl Fn(&TabId) -> bool) {
    FIELD_BOUNDS.with(|map| {
        if let Some(entry) = map.borrow_mut().get_mut(window) {
            entry.toolbar.retain(|tab, _| keep(tab));
        }
    });
}

pub fn retain_toolbar_popover_triggers(window: &str, keep: impl Fn(&TabId) -> bool) {
    FIELD_BOUNDS.with(|map| {
        if let Some(entry) = map.borrow_mut().get_mut(window) {
            entry.toolbar_triggers.retain(|(tab, _), _| keep(tab));
        }
    });
}

fn record_sidebar_site_button(window: &str, bounds: Bounds<Pixels>) {
    FIELD_BOUNDS.with(|map| {
        let mut map = map.borrow_mut();
        let entry = map.entry(window.to_owned()).or_default();
        entry.site_sidebar = Some(bounds);
    });
}

pub fn sidebar_site_button_bounds(window: &str) -> Option<Bounds<Pixels>> {
    FIELD_BOUNDS.with(|map| {
        map.borrow()
            .get(window)
            .and_then(|entry| entry.site_sidebar)
    })
}

pub fn sidebar_site_button_probe(window: String) -> AnyElement {
    canvas(
        move |bounds, _, _| record_sidebar_site_button(&window, bounds),
        |_, _, _, _| {},
    )
    .absolute()
    .inset_0()
    .into_any_element()
}

pub fn single_site_button_bounds(window: &str, tab: &TabId) -> Option<Bounds<Pixels>> {
    FIELD_BOUNDS.with(|map| {
        let map = map.borrow();
        let (owner, bounds) = map.get(window)?.single_site_toolbar.as_ref()?;
        (owner == tab).then_some(*bounds)
    })
}

pub fn single_site_button_probe(window: String, tab: TabId) -> AnyElement {
    canvas(
        move |bounds, _, _| {
            FIELD_BOUNDS.with(|map| {
                map.borrow_mut()
                    .entry(window.clone())
                    .or_default()
                    .single_site_toolbar = Some((tab.clone(), bounds));
            });
        },
        |_, _, _, _| {},
    )
    .absolute()
    .inset_0()
    .into_any_element()
}

pub fn pointer_in_sidebar_field(window: &str, point: Point<Pixels>) -> bool {
    FIELD_BOUNDS.with(|map| {
        map.borrow()
            .get(window)
            .and_then(|entry| entry.sidebar)
            .is_some_and(|bounds| bounds.contains(&point))
    })
}

pub fn pointer_in_sidebar_field_actions(window: &str, point: Point<Pixels>) -> bool {
    FIELD_BOUNDS.with(|map| {
        map.borrow()
            .get(window)
            .and_then(|entry| entry.sidebar_actions)
            .is_some_and(|bounds| bounds.contains(&point))
    })
}

pub fn toolbar_field_bounds(window: &str, tab: &TabId) -> Option<Bounds<Pixels>> {
    FIELD_BOUNDS.with(|map| {
        map.borrow()
            .get(window)
            .and_then(|entry| entry.toolbar.get(tab).copied())
    })
}

pub fn sidebar_field_probe(window: String) -> AnyElement {
    canvas(
        move |bounds, _, _| record_sidebar_field(&window, bounds),
        |_, _, _, _| {},
    )
    .absolute()
    .inset_0()
    .into_any_element()
}

pub fn sidebar_field_actions_probe(window: String) -> AnyElement {
    canvas(
        move |bounds, _, _| record_sidebar_field_actions(&window, bounds),
        |_, _, _, _| {},
    )
    .absolute()
    .inset_0()
    .into_any_element()
}

pub fn toolbar_field_probe(window: String, tab: TabId) -> AnyElement {
    canvas(
        move |bounds, _, _| record_toolbar_field(&window, tab.clone(), bounds),
        |_, _, _, _| {},
    )
    .absolute()
    .inset_0()
    .into_any_element()
}

pub fn address_field_buttons_held(c: &Chrome) -> bool {
    use ardia_state::windows::Popover;
    let sidebar = c.layout.sidebar_shows_address();
    let popover_held = match &c.window.chrome.popover {
        Some(Popover::SiteControls | Popover::BlockedPopups | Popover::Extensions) => true,
        Some(Popover::Zoom) => !c.ui.zoom_bubble,
        Some(Popover::Custom(name)) if name == crate::site::render::HIDDEN_ELEMENTS_POPOVER => true,
        Some(Popover::Cast(..)) => sidebar,
        _ => false,
    };
    let menu_held = match &c.ui.menu {
        Some((
            MenuTarget::Extensions
            | MenuTarget::ToolbarExtensions(..)
            | MenuTarget::Extension(_)
            | MenuTarget::CastRoutes,
            _,
        )) => sidebar,
        _ => false,
    };
    let sidebar_overlay = sidebar && c.host.extension_popup(&c.window.id).is_some();
    popover_held || menu_held || sidebar_overlay
}

pub fn address_field_held(c: &Chrome) -> bool {
    address_field_buttons_held(c) || matches!(c.ui.menu, Some((MenuTarget::UrlBar(..), _)))
}

pub fn address_field_hovered(c: &Chrome) -> bool {
    c.ui.url_hover || address_field_held(c)
}

pub fn split_address_field_hovered(c: &Chrome, tab: &TabId) -> bool {
    c.ui.toolbar_url_hover.as_ref() == Some(tab)
        || (c.is_active(tab) && address_field_buttons_held(c))
        || matches!(&c.ui.menu, Some((MenuTarget::UrlBar(owner, _), _)) if owner == tab)
}

pub fn address_field_buttons_hovered(c: &Chrome) -> bool {
    c.ui.url_buttons_hover || address_field_buttons_held(c)
}

fn native_menu_opened() {
    NATIVE_MENUS.with(|n| n.set(n.get() + 1));
}

fn native_menu_closed() {
    NATIVE_MENUS.with(|n| n.set(n.get().saturating_sub(1)));
}

pub fn native_menu_shown() -> bool {
    NATIVE_MENUS.with(Cell::get) > 0
}

pub fn native_menu_shown_in(window: gpui::WindowId) -> bool {
    NATIVE_MENU_WINDOWS.with(|windows| windows.borrow().contains_key(&window))
}

pub struct NativeMenuHold {
    window: gpui::WindowId,
}

impl Drop for NativeMenuHold {
    fn drop(&mut self) {
        native_menu_closed();
        NATIVE_MENU_WINDOWS.with(|windows| {
            let mut windows = windows.borrow_mut();
            if let Some(count) = windows.get_mut(&self.window) {
                if *count <= 1 {
                    windows.remove(&self.window);
                } else {
                    *count -= 1;
                }
            }
        });
    }
}

pub fn native_menu_hold(window: gpui::WindowId) -> NativeMenuHold {
    native_menu_opened();
    NATIVE_MENU_WINDOWS.with(|windows| {
        *windows.borrow_mut().entry(window).or_insert(0) += 1;
    });
    NativeMenuHold { window }
}

pub fn holders_of(c: &Chrome) -> Holders {
    use ardia_state::windows::Popover;
    let window = c.window.id.as_str();
    let popover = c.window.chrome.popover.as_ref();
    Holders {
        menu: c.ui.menu.is_some(),
        rename: c.ui.rename.is_some(),
        icon_picker: crate::sidebar::icon_picker::is_open(window),
        downloads: c.window.chrome.downloads_open || matches!(popover, Some(Popover::Downloads)),
        popover: popover.is_some_and(|p| !matches!(p, Popover::Downloads | Popover::History)),
        panel: c.window.chrome.command_bar.open,
        find: c
            .state
            .tabs
            .values()
            .any(|tab| tab.window_id == c.window.id && tab.live.find.open),
        history_menu: matches!(popover, Some(Popover::History)),
        extension_popup: c.host.extension_popup(&c.window.id).is_some(),
    }
}

pub fn note(c: &Chrome) -> bool {
    let held = holders_of(c).hold_hover();
    let prev = HELD.with(|h| {
        h.borrow_mut()
            .insert(c.window.id.as_str().to_owned(), held)
            .unwrap_or(false)
    });
    !prev && held
}

pub fn set(window: &str, held: bool) {
    HELD.with(|h| h.borrow_mut().insert(window.to_owned(), held));
}

pub fn note_slides(
    window: &str,
    dock: &crate::window::motion::Motion,
    peek: &crate::window::motion::Motion,
    now: Instant,
) {
    SLIDES.with(|slides| {
        let mut slides = slides.borrow_mut();
        let entry = slides.entry(window.to_owned()).or_default();
        entry.dock_until = dock.ends_at().filter(|_| dock.running(now));
        let peek_shown = peek.target() > 0.5;
        entry.peek_leaving_until = peek.ends_at().filter(|_| !peek_shown && peek.running(now));
        if !peek_shown {
            entry.peek_arrived_at = None;
        }
    });
}

pub fn note_peek_arrived(window: &str, at: Instant) {
    SLIDES.with(|slides| {
        slides
            .borrow_mut()
            .entry(window.to_owned())
            .or_default()
            .peek_arrived_at = Some(at);
    });
}

pub fn sidebar_sliding(window: &str) -> bool {
    let now = crate::sidebar::motion_clock::now();
    SLIDES.with(|slides| {
        slides
            .borrow()
            .get(window)
            .is_some_and(|slides| slides.sliding(now))
    })
}

pub fn dock_slides_left() -> Option<Duration> {
    let now = crate::sidebar::motion_clock::now();
    SLIDES.with(|slides| {
        slides
            .borrow()
            .values()
            .filter_map(|slides| slides.dock_until)
            .map(|until| until.saturating_duration_since(now))
            .filter(|left| !left.is_zero())
            .max()
    })
}

pub fn hover_held(window: &str) -> bool {
    native_menu_shown() || HELD.with(|h| h.borrow().get(window).copied().unwrap_or(false))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn any_owner_holds_hover() {
        assert!(!Holders::default().hold_hover());
        for holders in [
            Holders {
                menu: true,
                ..Default::default()
            },
            Holders {
                rename: true,
                ..Default::default()
            },
            Holders {
                icon_picker: true,
                ..Default::default()
            },
            Holders {
                downloads: true,
                ..Default::default()
            },
            Holders {
                popover: true,
                ..Default::default()
            },
            Holders {
                panel: true,
                ..Default::default()
            },
            Holders {
                find: true,
                ..Default::default()
            },
            Holders {
                history_menu: true,
                ..Default::default()
            },
            Holders {
                extension_popup: true,
                ..Default::default()
            },
        ] {
            assert!(holders.hold_hover());
        }
    }

    #[test]
    fn the_menu_bar_knows_how_long_the_dock_still_slides() {
        use crate::window::motion::Motion;
        let _clock = crate::tests::support::SteppedClock::start();
        let start = crate::sidebar::motion_clock::now();
        let peek = Motion::rest(0.0);
        let mut dock = Motion::rest(1.0);
        dock.go_spring(0.0, ardia_theme::motion::Spring::SIDEBAR_DOCK, start);
        note_slides("w-menu-slide-test", &dock, &peek, start);
        let left = dock_slides_left().expect("the dock is sliding");
        let end = dock.ends_at().expect("a spring ends");
        assert_eq!(left, end.duration_since(start));
        crate::sidebar::motion_clock::advance(left);
        assert_eq!(dock_slides_left(), None);
        crate::window::forget::forget_registered("w-menu-slide-test");
    }

    #[test]
    fn the_sidebar_counts_as_sliding_while_the_dock_moves_and_the_peek_comes_or_goes() {
        use crate::window::motion::{Curve, Motion};
        let start = Instant::now();
        let ms = |n: u64| start + Duration::from_millis(n);
        let mut dock = Motion::rest(0.0);
        let mut peek = Motion::rest(0.0);
        dock.go(1.0, Duration::from_millis(200), Curve::Linear, start);
        note_slides("w-slide-test", &dock, &peek, start);
        let slides = SLIDES.with(|s| s.borrow()["w-slide-test"]);
        assert!(slides.sliding(ms(150)));
        assert!(!slides.sliding(ms(201)));
        dock.snap(1.0);
        peek.go(1.0, Duration::from_millis(150), Curve::Linear, start);
        note_peek_arrived("w-slide-test", start);
        note_slides("w-slide-test", &dock, &peek, start);
        let slides = SLIDES.with(|s| s.borrow()["w-slide-test"]);
        assert!(slides.sliding(ms(399)));
        assert!(!slides.sliding(ms(401)));
        peek.go(0.0, Duration::from_millis(150), Curve::Linear, ms(500));
        note_slides("w-slide-test", &dock, &peek, ms(500));
        let slides = SLIDES.with(|s| s.borrow()["w-slide-test"]);
        assert_eq!(slides.peek_arrived_at, None);
        assert!(slides.sliding(ms(600)));
        assert!(!slides.sliding(ms(651)));
        peek.snap(0.0);
        dock.snap(1.0);
        note_slides("w-slide-test", &dock, &peek, ms(700));
        assert!(!sidebar_sliding("w-slide-test"));
    }

    #[test]
    fn a_native_menu_holds_hover_in_every_window_until_it_closes() {
        set("w-hold-test", false);
        assert!(!hover_held("w-hold-test"));
        native_menu_opened();
        assert!(hover_held("w-hold-test"));
        native_menu_closed();
        assert!(!hover_held("w-hold-test"));
        set("w-hold-test", true);
        assert!(hover_held("w-hold-test"));
        set("w-hold-test", false);
    }
}
