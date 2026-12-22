use std::collections::HashMap;

use ardia_state::windows::Popover;
use ardia_state::{Action, TabId};
use gpui::{
    Bounds, Hsla, Modifiers, MouseButton, Pixels, PlatformInput, Point, Quad, ScaledPixels,
    TestAppContext, point, px,
};

use super::support::MacGlass;
use super::support::{Browser, FRAME, InWindow, popover, setting};
use crate::host::UiHost as _;
use crate::host_data::{
    CastDevice, CastDeviceKind, CastDeviceState, CastPanel, ExtensionItem, ExtensionPopupView,
};
use crate::mock::HostCall;
use crate::msg::Msg;
use crate::site::SitePage;
use crate::site::model::BlockedPopupItem;

const BOUNDS_SLOP: f32 = 1.5;
const EXTENSIONS: [&str; 6] = ["Alpha", "Bravo", "Charlie", "Delta", "Echo", "Foxtrot"];

#[derive(Clone, Debug)]
struct FrameSnapshot {
    frame: usize,
    phase: &'static str,
    selectors: HashMap<&'static str, Bounds<Pixels>>,
    field_fill: Option<Hsla>,
    field_glass_tint: Option<Hsla>,
    button_fill_alpha: f32,
}

#[derive(Clone, Debug)]
struct FlickerSpec {
    name: &'static str,
    field_selector: &'static str,
    watched_selectors: Vec<&'static str>,
    glass_field: bool,
    button_selector: Option<&'static str>,
}

#[derive(PartialEq)]
struct Bar {
    setting: &'static str,
    field: &'static str,
    copy: &'static str,
    site_controls: &'static str,
    field_left: (f32, f32),
    watch: &'static [&'static str],
    extensions: usize,
}

const SIDEBAR: Bar = Bar {
    setting: "sidebar",
    field: "arc-address",
    copy: "field-copy",
    site_controls: "field-site-trailing",
    field_left: (16.0, 16.0),
    watch: &["sidebar-field-extensions"],
    extensions: 1,
};

const TOOLBAR: Bar = Bar {
    setting: "toolbar",
    field: "url-field",
    copy: "url-copy",
    site_controls: "url-site-controls",
    field_left: (16.0, 14.0),
    watch: &["url-zoom"],
    extensions: 0,
};

enum Open {
    Left,
    Right,
    Message(Popover),
}

#[derive(PartialEq)]
enum Shown {
    Popover(Popover),
    Menu,
    Cast,
    ExtensionPopup,
}

enum CloseAt {
    Target,
    Copy,
    FieldLeft,
    FieldCenter,
}

struct Case {
    name: &'static str,
    bar: &'static Bar,
    glass: bool,
    page: &'static str,
    extensions: usize,
    target: Option<&'static str>,
    open: Open,
    shown: Shown,
    panel: Option<&'static str>,
    close: CloseAt,
    watch: &'static [&'static str],
    hover_fill: bool,
}

impl Case {
    fn new(
        name: &'static str,
        bar: &'static Bar,
        target: Option<&'static str>,
        shown: Shown,
    ) -> Self {
        Case {
            name,
            bar,
            glass: false,
            page: "https://x.com/home",
            extensions: bar.extensions,
            target,
            open: Open::Left,
            shown,
            panel: None,
            close: CloseAt::Target,
            watch: bar.watch,
            hover_fill: false,
        }
    }

    fn site_controls(name: &'static str, bar: &'static Bar, glass: bool) -> Self {
        let shown = Shown::Popover(Popover::SiteControls);
        Case {
            glass,
            hover_fill: true,
            ..Case::new(name, bar, Some(bar.site_controls), shown)
        }
    }
}

fn hsla_diff(a: Hsla, b: Hsla) -> f32 {
    let ra = a.to_rgb();
    let rb = b.to_rgb();
    (ra.r - rb.r)
        .abs()
        .max((ra.g - rb.g).abs())
        .max((ra.b - rb.b).abs())
        .max((ra.a - rb.a).abs())
}

fn device_bounds_match(device: Bounds<ScaledPixels>, target: Bounds<Pixels>, scale: f32) -> bool {
    (device.origin.x.0 / scale - f32::from(target.origin.x)).abs() <= 2.0
        && (device.origin.y.0 / scale - f32::from(target.origin.y)).abs() <= 2.0
        && (device.size.width.0 / scale - f32::from(target.size.width)).abs() <= 2.0
        && (device.size.height.0 / scale - f32::from(target.size.height)).abs() <= 2.0
}

fn solid_fill_for(quads: &[Quad], bounds: Bounds<Pixels>, scale: f32) -> Option<Hsla> {
    quads
        .iter()
        .filter(|q| device_bounds_match(q.bounds, bounds, scale))
        .filter_map(|q| q.background.as_solid())
        .filter(|c| c.a > 0.001)
        .max_by(|a, b| a.a.total_cmp(&b.a))
}

fn snapshot_from_window(
    window: &gpui::Window,
    frame: usize,
    phase: &'static str,
    spec: &FlickerSpec,
) -> FrameSnapshot {
    let scale = window.scale_factor();
    let quads = window.painted_quads();
    let selectors: HashMap<_, _> = spec
        .watched_selectors
        .iter()
        .copied()
        .chain([spec.field_selector])
        .chain(spec.button_selector)
        .filter_map(|sel| window.debug_bounds(sel).map(|bounds| (sel, bounds)))
        .collect();
    let field_bounds = selectors.get(spec.field_selector).copied();
    let field_glass_tint = field_bounds.and_then(|bounds| {
        let scene = window.rendered_scene();
        scene
            .liquid_glass_regions
            .iter()
            .filter(|region| region.alpha > 0.01)
            .filter(|region| device_bounds_match(region.bounds, bounds, scale))
            .filter_map(|region| region.tint.map(Hsla::from))
            .max_by(|a, b| a.a.total_cmp(&b.a))
    });
    FrameSnapshot {
        frame,
        phase,
        field_fill: field_bounds.and_then(|bounds| solid_fill_for(&quads, bounds, scale)),
        field_glass_tint,
        button_fill_alpha: spec
            .button_selector
            .and_then(|sel| selectors.get(sel))
            .and_then(|bounds| solid_fill_for(&quads, *bounds, scale))
            .map_or(0.0, |c| c.a),
        selectors,
    }
}

fn track_dips(
    violations: &mut Vec<String>,
    what: String,
    frames: &[FrameSnapshot],
    holds: impl Fn(&FrameSnapshot) -> bool,
) {
    let mut dipped_at: Option<usize> = None;
    for snap in frames.iter().skip(1) {
        if !holds(snap) {
            dipped_at.get_or_insert(snap.frame);
        } else if let Some(at) = dipped_at.take() {
            violations.push(format!(
                "{what} flickered at frame {at} ({}) and recovered at frame {} ({})",
                frames[at].phase, snap.frame, snap.phase
            ));
        }
    }
    if let Some(at) = dipped_at {
        let phase = frames[at].phase;
        violations.push(format!(
            "{what} dropped at frame {at} ({phase}) and stayed off"
        ));
    }
}

fn check_no_flicker(spec: &FlickerSpec, frames: &[FrameSnapshot]) -> Vec<String> {
    let mut violations = Vec::new();
    let name = spec.name;
    let Some(first) = frames.first() else {
        return vec![format!("[{name}] no frames captured")];
    };

    let checked_selectors = std::iter::once(spec.field_selector).chain(
        spec.watched_selectors
            .iter()
            .copied()
            .filter(|&sel| sel != spec.field_selector),
    );
    for sel in checked_selectors {
        let Some(base) = first.selectors.get(sel).copied() else {
            violations.push(format!(
                "[{name}] baseline frame 0 ({}) missing watched selector {sel:?}",
                first.phase
            ));
            continue;
        };
        let steady = |bounds: &Bounds<Pixels>| {
            [
                bounds.origin.x - base.origin.x,
                bounds.origin.y - base.origin.y,
                bounds.size.width - base.size.width,
                bounds.size.height - base.size.height,
            ]
            .iter()
            .all(|delta| f32::from(*delta).abs() <= BOUNDS_SLOP)
        };
        track_dips(
            &mut violations,
            format!("[{name}] selector {sel:?} at {base:?}"),
            frames,
            |snap| snap.selectors.get(sel).is_some_and(steady),
        );
    }

    let (kind, read): (&str, fn(&FrameSnapshot) -> Option<Hsla>) = if spec.glass_field {
        ("glass tint", |s| s.field_glass_tint)
    } else {
        ("solid fill", |s| s.field_fill)
    };
    match read(first) {
        None => violations.push(format!(
            "[{name}] baseline frame 0 ({}) missing expected {kind} on {:?}",
            first.phase, spec.field_selector
        )),
        Some(base) => track_dips(
            &mut violations,
            format!("[{name}] address field {kind} {base:?}"),
            frames,
            |snap| read(snap).is_some_and(|c| hsla_diff(c, base) <= 0.02),
        ),
    }

    if let Some(btn) = spec.button_selector {
        let base = first.button_fill_alpha;
        if base <= 0.01 {
            violations.push(format!(
                "[{name}] baseline frame 0 ({}) missing hover fill on button {btn:?} (alpha={base:.3})",
                first.phase
            ));
        } else {
            track_dips(
                &mut violations,
                format!("[{name}] hovered button {btn:?} fill {base:.3}"),
                frames,
                |snap| snap.button_fill_alpha >= base * 0.5,
            );
        }
    }

    violations
}

struct Film<'a> {
    browser: &'a Browser,
    spec: FlickerSpec,
    frames: Vec<FrameSnapshot>,
}

impl Film<'_> {
    fn shot(&mut self, cx: &mut TestAppContext, input: Option<PlatformInput>, phase: &'static str) {
        let frame = self.frames.len();
        let spec = &self.spec;
        let snapshot = cx.in_window(self.browser.handle.into(), |_, window, cx| {
            if let Some(input) = input {
                window.dispatch_event(input, cx);
            }
            window.refresh();
            window.draw(cx).clear(cx);
            snapshot_from_window(window, frame, phase, spec)
        });
        self.frames.push(snapshot);
    }

    fn settle(&mut self, cx: &mut TestAppContext, phase: &'static str, count: usize) {
        for _ in 0..count {
            self.shot(cx, None, phase);
            cx.run_until_parked();
            self.shot(cx, None, phase);
            crate::sidebar::motion_clock::advance(FRAME);
            cx.executor().advance_clock(FRAME);
            cx.run_until_parked();
        }
    }

    fn assert_clean(&self) {
        let violations = check_no_flicker(&self.spec, &self.frames);
        assert!(
            violations.is_empty(),
            "{} flicker violation(s):\n{}",
            violations.len(),
            violations.join("\n")
        );
    }
}

fn mouse_move(position: Point<Pixels>) -> Option<PlatformInput> {
    Some(PlatformInput::MouseMove(gpui::MouseMoveEvent {
        position,
        pressed_button: None,
        modifiers: Modifiers::none(),
    }))
}

fn mouse_down(position: Point<Pixels>, button: MouseButton) -> Option<PlatformInput> {
    Some(PlatformInput::MouseDown(gpui::MouseDownEvent {
        button,
        position,
        modifiers: Modifiers::none(),
        click_count: 1,
        first_mouse: false,
    }))
}

fn mouse_up(position: Point<Pixels>, button: MouseButton) -> Option<PlatformInput> {
    Some(PlatformInput::MouseUp(gpui::MouseUpEvent {
        button,
        position,
        modifiers: Modifiers::none(),
        click_count: 1,
    }))
}

fn hover_field_and_find(
    browser: &Browser,
    cx: &mut TestAppContext,
    field: &'static str,
    target: &'static str,
) -> (Point<Pixels>, Point<Pixels>) {
    let field_bounds = browser
        .bounds(cx, field)
        .unwrap_or_else(|| panic!("{field} missing"));
    let hover_at = if field == SIDEBAR.field && target != field {
        browser
            .bounds(cx, "arc-address-actions")
            .unwrap_or(field_bounds)
            .center()
    } else {
        field_bounds.center()
    };
    let mut visual = browser.visual(cx);
    visual.simulate_mouse_move(hover_at, None, Modifiers::none());
    visual.run_until_parked();
    browser.redraw(cx);
    let target_bounds = browser
        .bounds(cx, target)
        .unwrap_or_else(|| panic!("{target} missing while hovering {field}"));
    (field_bounds.center(), target_bounds.center())
}

fn extension(index: usize) -> ExtensionItem {
    ExtensionItem {
        id: format!("ext-{}", (b'a' + index as u8) as char),
        name: EXTENSIONS[index].into(),
        enabled: true,
        pinned: true,
        pinned_index: Some(index as u32),
        has_action: true,
        ..ExtensionItem::default()
    }
}

fn open_case_browser(cx: &mut TestAppContext, case: &Case) -> (Browser, TabId) {
    let extensions = case.extensions;
    let browser = Browser::open_with(cx, |host| {
        if extensions > 0 {
            host.set_extensions((0..extensions).map(extension).collect());
        }
    });
    browser.visual(cx).composite_mac_glass(case.glass);
    crate::look::note_liquid_glass_available(case.glass);
    setting(&browser, cx, "addressBar", case.bar.setting);
    setting(&browser, cx, "addressBarButtons", "hover");
    setting(&browser, cx, "showBookmarks", false);
    let tint = if case.glass { 0.5 } else { 0.0 };
    setting(&browser, cx, "glassTintAmount", tint);
    if case.glass {
        setting(&browser, cx, "appearance", "dark");
    }
    let tab = browser.new_tab(cx, case.page);
    if *case.bar == TOOLBAR {
        let zoom = Action::SetZoom {
            tab: tab.clone(),
            zoom: 1.25,
        };
        browser.act(cx, zoom);
        let popups = vec![BlockedPopupItem {
            id: "p1".into(),
            url: "https://popup.example".into(),
            origin: "https://x.com".into(),
        }];
        let page = SitePage {
            popups,
            ..SitePage::default()
        };
        browser.host.set_site_page(tab.clone(), Some(page));
    }
    if case.shown == Shown::Cast {
        let device = CastDevice {
            id: "tv".into(),
            name: "Living Room TV".into(),
            kind: CastDeviceKind::Tv,
            state: CastDeviceState::Connected,
            route_id: "route-1".into(),
            modes: 2,
            ..CastDevice::default()
        };
        let panel = CastPanel {
            tab: Some(tab.clone()),
            dialog_id: 1,
            header: String::new(),
            devices: vec![device],
            permission_rejected: false,
            screen: false,
        };
        browser.host.set_cast_panel(tab.clone(), Some(panel));
    }
    browser.redraw(cx);
    (browser, tab)
}

fn is_shown(browser: &Browser, cx: &mut TestAppContext, shown: &Shown) -> bool {
    match shown {
        Shown::Popover(expected) => popover(browser).as_ref() == Some(expected),
        Shown::Menu => browser.view(cx, |v| v.ui().menu.is_some()),
        Shown::Cast => matches!(popover(browser), Some(Popover::Cast(..))),
        Shown::ExtensionPopup => browser.host.extension_popup(&browser.window).is_some(),
    }
}

fn answer_host(browser: &Browser, cx: &mut TestAppContext, case: &Case, tab: TabId) {
    let calls = browser.host.take_calls();
    match case.shown {
        Shown::Cast => {
            assert!(
                calls.contains(&HostCall::Cast(tab.clone())),
                "{}",
                case.name
            );
            let window = browser.window.clone();
            let popover = Some(Popover::Cast(tab, 1));
            browser.act(cx, Action::SetPopover { window, popover });
        }
        Shown::ExtensionPopup => {
            let extension = "ext-a".into();
            let call = HostCall::Extension { tab, extension };
            assert!(calls.contains(&call), "{}", case.name);
            let popup = ExtensionPopupView {
                extension_id: "ext-a".into(),
                anchor: browser.host.take_extension_anchor(),
                name: "Alpha".into(),
                view: None,
                size: (280.0, 220.0),
                content_scale: None,
                sized: true,
            };
            browser
                .host
                .set_extension_popup(browser.window.clone(), Some(popup));
        }
        Shown::Popover(_) | Shown::Menu => {}
    }
}

fn run_case(cx: &mut TestAppContext, case: Case) {
    let (browser, tab) = open_case_browser(cx, &case);
    let (bar, name) = (case.bar, case.name);
    let target_selector = case.target.unwrap_or(bar.field);
    let (field_center, target) = hover_field_and_find(&browser, cx, bar.field, target_selector);
    let close = match case.close {
        CloseAt::Target => target,
        CloseAt::Copy => browser.drawn(cx, bar.copy).center(),
        CloseAt::FieldLeft => {
            let (x, y) = bar.field_left;
            browser.drawn(cx, bar.field).origin + point(px(x), px(y))
        }
        CloseAt::FieldCenter => field_center,
    };
    let sidebar_left_close = *bar == SIDEBAR && matches!(case.close, CloseAt::FieldLeft);
    let mut watched_selectors =
        if case.page.is_empty() || (sidebar_left_close && case.target.is_some()) {
            Vec::new()
        } else if sidebar_left_close {
            vec!["url-trail-shown"]
        } else {
            vec!["url-trail-shown", bar.copy, bar.site_controls]
        };
    if !sidebar_left_close {
        watched_selectors.extend(case.watch);
    }
    let spec = FlickerSpec {
        name,
        field_selector: bar.field,
        watched_selectors,
        glass_field: case.glass && *bar == SIDEBAR,
        button_selector: case.hover_fill.then_some(target_selector),
    };
    let mut film = Film {
        browser: &browser,
        spec,
        frames: Vec::new(),
    };

    crate::sidebar::motion_clock::step_by_hand();
    film.shot(cx, mouse_move(target), "hover");
    for _ in 0..6 {
        crate::sidebar::motion_clock::advance(FRAME);
        cx.executor().advance_clock(FRAME);
        cx.run_until_parked();
        film.shot(cx, None, "warmup");
    }
    film.frames.clear();
    browser.host.take_calls();
    film.shot(cx, None, "hover-steady");

    let button = match &case.open {
        Open::Left => Some(MouseButton::Left),
        Open::Right => Some(MouseButton::Right),
        Open::Message(opened) => {
            let msg = Msg::TogglePopover(opened.clone());
            let opened = browser
                .handle
                .update(cx, |view, window, cx| view.handle(msg, window, cx));
            opened.expect("open");
            None
        }
    };
    if let Some(button) = button {
        film.shot(cx, mouse_down(target, button), "open-down");
        cx.run_until_parked();
        film.shot(cx, None, "open-down-after");
        film.shot(cx, mouse_up(target, button), "open-up");
        cx.run_until_parked();
    }
    answer_host(&browser, cx, &case, tab);
    film.settle(cx, "open-settle", 8);
    assert!(is_shown(&browser, cx, &case.shown), "{name}: did not open");
    if let Some(panel) = case.panel {
        assert!(
            browser.bounds(cx, panel).is_some(),
            "{name}: {panel} renders"
        );
    }

    if close != target {
        film.shot(cx, mouse_move(close), "move-before-close");
        cx.run_until_parked();
    }
    film.shot(cx, mouse_down(close, MouseButton::Left), "close-down-0");
    cx.run_until_parked();
    film.shot(cx, None, "close-down-1");
    cx.run_until_parked();
    film.shot(cx, None, "close-down-2");
    film.shot(cx, mouse_up(close, MouseButton::Left), "close-up");
    cx.run_until_parked();
    film.settle(cx, "close-settle", 12);
    crate::sidebar::motion_clock::run_freely();

    assert!(
        !is_shown(&browser, cx, &case.shown),
        "{name}: did not close"
    );
    assert_eq!(popover(&browser), None, "{name}");
    if let Some(panel) = case.panel {
        assert!(
            browser.bounds(cx, panel).is_none(),
            "{name}: {panel} unmounts"
        );
    }
    film.assert_clean();
}

#[gpui::test]
fn sidebar_search_bar_popovers_and_menus_never_flicker(cx: &mut TestAppContext) {
    let bar = &SIDEBAR;
    let action = "toolbar-action:ext-a";
    for case in [
        Case::site_controls("sidebar site controls (classic)", bar, false),
        Case::site_controls("sidebar site controls (glass)", bar, true),
        Case {
            close: CloseAt::Copy,
            hover_fill: false,
            ..Case::site_controls("sidebar site controls closed from copy", bar, false)
        },
        Case {
            extensions: 6,
            close: CloseAt::FieldLeft,
            watch: &["toolbar-extensions"],
            ..Case::new(
                "sidebar extensions menu",
                bar,
                Some("toolbar-extensions"),
                Shown::Menu,
            )
        },
        Case {
            extensions: 6,
            open: Open::Right,
            close: CloseAt::FieldLeft,
            ..Case::new("sidebar url context menu", bar, None, Shown::Menu)
        },
        Case {
            extensions: 6,
            panel: Some("cast-popover"),
            watch: &["toolbar-cast"],
            hover_fill: true,
            ..Case::new(
                "sidebar cast popover",
                bar,
                Some("toolbar-cast"),
                Shown::Cast,
            )
        },
        Case {
            page: "",
            extensions: 6,
            close: CloseAt::FieldLeft,
            watch: &["sidebar-field-extensions", "toolbar-extensions"],
            ..Case::new(
                "empty tab extensions menu",
                bar,
                Some("toolbar-extensions"),
                Shown::Menu,
            )
        },
        Case {
            panel: Some("extension-popup"),
            watch: &["toolbar-action:ext-a"],
            ..Case::new(
                "sidebar extension popup",
                bar,
                Some(action),
                Shown::ExtensionPopup,
            )
        },
    ] {
        run_case(cx, case);
    }
}

#[gpui::test]
fn toolbar_search_bar_popovers_and_menus_never_flicker(cx: &mut TestAppContext) {
    let bar = &TOOLBAR;
    let hidden = Popover::Custom(crate::site::render::HIDDEN_ELEMENTS_POPOVER.into());
    let zoom = Shown::Popover(Popover::Zoom);
    let popups = Shown::Popover(Popover::BlockedPopups);
    for case in [
        Case::site_controls("toolbar site controls (classic)", bar, false),
        Case::site_controls("toolbar site controls (glass)", bar, true),
        Case {
            hover_fill: true,
            ..Case::new("toolbar zoom", bar, Some("url-zoom"), zoom)
        },
        Case {
            open: Open::Message(Popover::BlockedPopups),
            panel: Some("site-blocked-popups"),
            close: CloseAt::FieldCenter,
            ..Case::new("toolbar blocked popups", bar, None, popups)
        },
        Case {
            open: Open::Message(hidden.clone()),
            panel: Some("site-hidden-elements"),
            close: CloseAt::FieldCenter,
            ..Case::new("toolbar hidden elements", bar, None, Shown::Popover(hidden))
        },
        Case {
            close: CloseAt::Copy,
            hover_fill: false,
            ..Case::site_controls("toolbar site controls closed from copy", bar, false)
        },
        Case {
            open: Open::Right,
            close: CloseAt::FieldLeft,
            ..Case::new("toolbar url context menu", bar, None, Shown::Menu)
        },
    ] {
        run_case(cx, case);
    }
}

#[gpui::test]
fn clicking_outside_search_bar_to_close_popover_collapses_cleanly_without_stuck_hover(
    cx: &mut TestAppContext,
) {
    for bar in [&SIDEBAR, &TOOLBAR] {
        let browser = Browser::open(cx);
        setting(&browser, cx, "addressBar", bar.setting);
        setting(&browser, cx, "addressBarButtons", "hover");
        browser.new_tab(cx, "https://x.com/home");
        browser.redraw(cx);

        let (mode, button) = (bar.setting, bar.site_controls);
        let (_, btn_center) = hover_field_and_find(&browser, cx, bar.field, button);
        let outside = browser.drawn(cx, "content-card");
        let mut visual = browser.visual(cx);
        visual.simulate_click(btn_center, Modifiers::none());
        visual.run_until_parked();
        assert_eq!(popover(&browser), Some(Popover::SiteControls));
        visual.simulate_mouse_move(outside.center(), None, Modifiers::none());
        visual.simulate_click(outside.center(), Modifiers::none());
        visual.run_until_parked();
        browser.redraw(cx);
        assert_eq!(popover(&browser), None);
        assert!(
            !browser.view(cx, |v| v.ui().url_hover),
            "{mode}: url_hover must clear when dismissed from outside"
        );
        assert!(
            !browser.view(cx, |v| v.ui().url_buttons_hover),
            "{mode}: url_buttons_hover must clear when dismissed from outside"
        );
        for collapsed in [button, "url-trail-shown"] {
            assert!(
                browser.bounds(cx, collapsed).is_none(),
                "{mode}: {collapsed} must collapse when dismissed from outside"
            );
        }
    }
}

#[gpui::test]
fn escape_while_pointer_rests_on_search_bar_never_bounces(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    setting(&browser, cx, "addressBar", "sidebar");
    setting(&browser, cx, "addressBarButtons", "hover");
    browser.new_tab(cx, "https://x.com/home");
    browser.redraw(cx);

    let (_, btn_center) = hover_field_and_find(&browser, cx, "arc-address", "field-site-trailing");
    let mut visual = browser.visual(cx);
    visual.simulate_click(btn_center, Modifiers::none());
    visual.run_until_parked();
    assert_eq!(popover(&browser), Some(Popover::SiteControls));
    let watched = ["field-site-trailing", "url-trail-shown"];
    let mut film = Film {
        browser: &browser,
        spec: FlickerSpec {
            name: "escape dismisses without bounce",
            field_selector: "arc-address",
            watched_selectors: watched.to_vec(),
            glass_field: false,
            button_selector: None,
        },
        frames: Vec::new(),
    };
    film.shot(cx, None, "before-escape");
    for sel in watched {
        let visible = film.frames[0].selectors.contains_key(sel);
        assert!(visible, "{sel} must be visible before Escape");
    }

    let keystroke = gpui::Keystroke::parse("escape").expect("escape");
    let down = PlatformInput::KeyDown(gpui::KeyDownEvent {
        keystroke: keystroke.clone(),
        is_held: false,
        prefer_character_input: false,
    });
    film.shot(cx, Some(down), "escape-down");
    cx.run_until_parked();
    let up = PlatformInput::KeyUp(gpui::KeyUpEvent { keystroke });
    film.shot(cx, Some(up), "escape-up");
    cx.run_until_parked();
    assert_eq!(popover(&browser), None, "Escape must close Site Controls");
    for _ in 0..8 {
        film.shot(cx, None, "after-escape");
        cx.run_until_parked();
    }
    for sel in watched {
        let transitions = film
            .frames
            .windows(2)
            .filter(|pair| {
                pair[0].selectors.contains_key(sel) != pair[1].selectors.contains_key(sel)
            })
            .count();
        assert!(
            transitions <= 1,
            "{sel} visibility bounced {transitions} times across Escape dismissal"
        );
    }
}
