use ardia_state::downloads::{Download, DownloadState};
use ardia_state::settings::SettingsPatch;
use ardia_state::shortcuts::Platform;
use ardia_state::{Action, DownloadId, ProfilePatch};
use ardia_theme::ProfileColor;
use gpui::{Bounds, Pixels, TestAppContext, VisualTestContext};

use super::support::{AnyWindow, Browser, OpenWindow};
use crate::UiHost;
use crate::window::caption_buttons::{corner_in_strip, draw_as};

const LIGHT: f32 = 14.0;
const LIGHT_PITCH: f32 = 23.0;

struct DrawnAsLinux;

impl DrawnAsLinux {
    fn on() -> DrawnAsLinux {
        draw_as(Some(Platform::Linux));
        DrawnAsLinux
    }
}

impl Drop for DrawnAsLinux {
    fn drop(&mut self) {
        draw_as(None);
        crate::window::client_frame::run_on_desktop("");
        crate::sidebar::motion_clock::run_freely();
    }
}

fn set(browser: &Browser, cx: &mut TestAppContext, key: &str, value: &str) {
    browser.patch(cx, SettingsPatch::new().set(key, value));
    browser.redraw(cx);
}

const CAPTIONS: [&str; 3] = ["caption-minimize", "caption-maximize", "caption-close"];
const LIGHTS: [&str; 3] = [
    "traffic-light-close",
    "traffic-light-minimize",
    "traffic-light-zoom",
];
const NAV: [&str; 3] = ["arc-back", "arc-forward", "arc-reload"];

struct Row<'a> {
    browser: &'a Browser,
    case: String,
}

impl Row<'_> {
    fn at(&self, cx: &mut TestAppContext, selector: &'static str) -> Bounds<Pixels> {
        self.browser
            .bounds(cx, selector)
            .unwrap_or_else(|| panic!("{}: {selector} is drawn", self.case))
    }

    fn absent(&self, cx: &mut TestAppContext, selectors: &[&'static str]) {
        for selector in selectors {
            assert!(
                self.browser.bounds(cx, selector).is_none(),
                "{}: no {selector}",
                self.case
            );
        }
    }

    fn left_to_right(&self, cx: &mut TestAppContext, selectors: &[&'static str]) -> Pixels {
        let placed: Vec<_> = selectors.iter().map(|s| self.at(cx, s)).collect();
        for (pair, names) in placed.windows(2).zip(selectors.windows(2)) {
            let (a, b) = (pair[0], pair[1]);
            assert!(
                a.right() <= b.left(),
                "{}: {} {a:?} ends before {} {b:?}",
                self.case,
                names[0],
                names[1]
            );
            assert!(
                (a.center().y - b.center().y).abs() < gpui::px(1.0),
                "{}: {} and {} share a row",
                self.case,
                names[0],
                names[1]
            );
        }
        placed[0].center().y
    }
}

fn middle(browser: &Browser, cx: &mut TestAppContext) -> Pixels {
    browser.update(cx, |_, window, _| window.viewport_size().width / 2.0)
}

fn sidebar_right(browser: &Browser, cx: &mut TestAppContext) -> Pixels {
    browser.drawn(cx, "sidebar-header").right()
}

#[gpui::test]
fn linux_sidebar_top_row_follows_each_window_buttons_style(cx: &mut TestAppContext) {
    let _linux = DrawnAsLinux::on();
    let browser = Browser::open(cx);
    browser.new_tab(cx, "https://example.com/");
    set(&browser, cx, "addressBar", "sidebar");
    let row = |style: &str| Row {
        browser: &browser,
        case: format!("address in the sidebar, {style}"),
    };

    set(&browser, cx, "windowButtons", "hidden");
    let hidden = row("hidden");
    hidden.absent(cx, &CAPTIONS);
    hidden.absent(cx, &LIGHTS);
    hidden.left_to_right(
        cx,
        &[
            "arc-sidebar-toggle",
            "arc-back",
            "arc-forward",
            "arc-reload",
            "app-menu",
        ],
    );
    let toggle = hidden.at(cx, "arc-sidebar-toggle");
    assert!(
        toggle.left() < gpui::px(20.0),
        "the toggle takes the far left: {toggle:?}"
    );
    let menu = hidden.at(cx, "app-menu");
    assert!(
        sidebar_right(&browser, cx) - menu.right() < gpui::px(16.0),
        "the menu sits at the far right: {menu:?}"
    );

    set(&browser, cx, "windowButtons", "native");
    let native = row("native");
    native.absent(cx, &LIGHTS);
    let captions_y = native.left_to_right(
        cx,
        &[
            "app-menu",
            "caption-minimize",
            "caption-maximize",
            "caption-close",
        ],
    );
    let nav_y = native.left_to_right(
        cx,
        &[
            "arc-sidebar-toggle",
            "arc-back",
            "arc-forward",
            "arc-reload",
        ],
    );
    assert!(
        captions_y < nav_y,
        "the window buttons get their own row above the toggle and nav"
    );
    let menu = native.at(cx, "app-menu");
    assert!(menu.left() < gpui::px(20.0), "{menu:?}");

    set(&browser, cx, "windowButtons", "trafficLights");
    let lights = row("traffic lights");
    lights.absent(cx, &CAPTIONS);
    let lights_y = lights.left_to_right(
        cx,
        &[
            "traffic-light-close",
            "traffic-light-minimize",
            "traffic-light-zoom",
            "app-menu",
        ],
    );
    let nav_y = lights.left_to_right(
        cx,
        &[
            "arc-sidebar-toggle",
            "arc-back",
            "arc-forward",
            "arc-reload",
        ],
    );
    assert!(
        lights_y < nav_y,
        "the lights and menu get their own row above the toggle and nav"
    );
    let menu = lights.at(cx, "app-menu");
    assert!(sidebar_right(&browser, cx) - menu.right() < gpui::px(16.0));
    let scale = crate::scale::current();
    let placed: Vec<_> = LIGHTS.iter().map(|s| lights.at(cx, s)).collect();
    for (index, light) in placed.iter().enumerate() {
        assert!((f32::from(light.size.width) / scale - LIGHT).abs() < 0.01);
        if index > 0 {
            let step = f32::from(light.center().x - placed[index - 1].center().x) / scale;
            assert!((step - LIGHT_PITCH).abs() < 0.01, "{step}");
        }
    }
}

#[gpui::test]
fn linux_reload_stays_in_the_sidebar_at_its_default_width(cx: &mut TestAppContext) {
    let _linux = DrawnAsLinux::on();
    let browser = Browser::open(cx);
    browser.new_tab(cx, "https://example.com/");
    set(&browser, cx, "addressBar", "sidebar");
    set(
        &browser,
        cx,
        "sidebarWidth",
        &ardia_theme::layout::DEFAULT_SIDEBAR_WIDTH.to_string(),
    );
    for style in ["hidden", "native", "trafficLights"] {
        set(&browser, cx, "windowButtons", style);
        for selector in NAV {
            assert!(
                browser.bounds(cx, selector).is_some(),
                "{style}: {selector} fits at the default width"
            );
        }
    }
}

#[gpui::test]
fn linux_toolbar_and_top_tabs_follow_each_window_buttons_style(cx: &mut TestAppContext) {
    let _linux = DrawnAsLinux::on();
    let browser = Browser::open(cx);
    for layout in ["sidebar", "top"] {
        set(&browser, cx, "tabLayout", layout);
        let middle = middle(&browser, cx);
        let row = |style: &str| Row {
            browser: &browser,
            case: format!("{layout}, {style}"),
        };

        set(&browser, cx, "windowButtons", "native");
        let native = row("native");
        native.absent(cx, &LIGHTS);
        native.left_to_right(
            cx,
            &[
                "app-menu",
                "caption-minimize",
                "caption-maximize",
                "caption-close",
            ],
        );
        let corner = native.at(cx, "caption-corner");
        assert!(
            corner.left() > middle,
            "{layout}: at the top right {corner:?}"
        );
        for selector in CAPTIONS {
            assert!(corner.contains(&native.at(cx, selector).center()));
        }

        set(&browser, cx, "windowButtons", "trafficLights");
        let lights = row("traffic lights");
        lights.absent(cx, &CAPTIONS);
        lights.left_to_right(cx, &LIGHTS);
        assert!(lights.at(cx, "traffic-light-zoom").right() < middle);
        let menu = lights.at(cx, "app-menu");
        if layout == "sidebar" {
            assert!(
                sidebar_right(&browser, cx) - menu.right() < gpui::px(16.0),
                "{layout}: the menu ends the sidebar header {menu:?}"
            );
        } else {
            assert!(menu.left() > middle, "{layout}: {menu:?}");
        }

        set(&browser, cx, "windowButtons", "hidden");
        let hidden = row("hidden");
        hidden.absent(cx, &CAPTIONS);
        hidden.absent(cx, &LIGHTS);
        let menu = hidden.at(cx, "app-menu");
        if layout == "sidebar" {
            assert!(
                sidebar_right(&browser, cx) - menu.right() < gpui::px(16.0),
                "{layout}: no menu in the traffic-light slot {menu:?}"
            );
        } else {
            assert!(menu.left() > middle, "{layout}: {menu:?}");
        }
    }
}

fn press(browser: &Browser, cx: &mut TestAppContext, selector: &'static str) {
    browser.click(cx, selector);
}

fn window_state(browser: &Browser, cx: &mut TestAppContext) -> (bool, usize) {
    let maximized = browser.update(cx, |_, window, _| window.is_maximized());
    let visual = browser.visual(cx);
    (maximized, visual.window_minimizes())
}

#[gpui::test]
fn linux_window_buttons_minimize_maximize_and_close_the_window(cx: &mut TestAppContext) {
    let _linux = DrawnAsLinux::on();
    for (style, minimize, maximize, close) in [
        (
            "native",
            "caption-minimize",
            "caption-maximize",
            "caption-close",
        ),
        (
            "trafficLights",
            "traffic-light-minimize",
            "traffic-light-zoom",
            "traffic-light-close",
        ),
    ] {
        let browser = Browser::open(cx);
        set(&browser, cx, "windowButtons", style);
        let (maximized, minimizes) = window_state(&browser, cx);
        assert!(!maximized, "{style}");
        press(&browser, cx, maximize);
        assert_eq!(
            window_state(&browser, cx),
            (true, minimizes),
            "{style}: maximize"
        );
        if style == "native" {
            assert!(
                browser.bounds(cx, "caption-restore").is_some(),
                "a maximized window offers Restore Down"
            );
            press(&browser, cx, "caption-restore");
        } else {
            press(&browser, cx, maximize);
        }
        assert_eq!(
            window_state(&browser, cx),
            (false, minimizes),
            "{style}: restore"
        );
        press(&browser, cx, minimize);
        assert_eq!(
            window_state(&browser, cx),
            (false, minimizes + 1),
            "{style}: minimize"
        );
        browser.host.take_calls();
        press(&browser, cx, close);
        let calls = browser.host.take_calls();
        assert!(
            calls.iter().any(|call| matches!(
                call,
                crate::mock::HostCall::CloseWindow(window) if window == &browser.window
            )),
            "{style}: close closes the window: {calls:?}"
        );
    }
}

fn add_download(browser: &Browser, cx: &mut TestAppContext) {
    let download = Box::new(Download {
        id: DownloadId::new("d-1"),
        url: "https://example.com/file.zip".into(),
        filename: "file.zip".into(),
        path: "/tmp/file.zip".into(),
        state: DownloadState::Downloading,
        failure_reason: None,
        paused: false,
        dangerous: None,
        received: 5e6,
        total: 1e7,
        speed: 1e6,
        mime_type: "application/zip".into(),
        profile: None,
        off_the_record: None,
        staging: None,
        start_time: None,
        file: None,
        extra: Default::default(),
    });
    browser.act(cx, Action::UpsertDownload { download });
}

fn two_profiles(cx: &mut TestAppContext, name: &str) -> Browser {
    let name = name.to_owned();
    Browser::open_with(cx, move |host| {
        host.dispatch(Action::CreateProfile {
            name: "Markets".into(),
            color: Some(ProfileColor::Blue),
            icon: None,
        });
        let first = host.store().snapshot().profile_order[0].clone();
        host.dispatch(Action::UpdateProfile {
            profile: first,
            patch: ProfilePatch {
                name: Some(name),
                ..Default::default()
            },
        });
    })
}

fn apart(a: Bounds<Pixels>, b: Bounds<Pixels>) -> bool {
    a.right() <= b.left() || b.right() <= a.left()
}

#[gpui::test]
fn linux_header_menu_keeps_inside_the_sidebar_beside_profile_and_downloads(
    cx: &mut TestAppContext,
) {
    let _linux = DrawnAsLinux::on();
    for (width, name, downloads) in [
        (160.0, "Work", true),
        (190.0, "A rather long profile name for the header", false),
    ] {
        let browser = two_profiles(cx, name);
        set(&browser, cx, "addressBar", "toolbar");
        set(&browser, cx, "sidebarWidth", &width.to_string());
        if downloads {
            add_download(&browser, cx);
        }
        for side in ["left", "right"] {
            set(&browser, cx, "sidebarSide", side);
            for style in ["hidden", "trafficLights"] {
                set(&browser, cx, "windowButtons", style);
                let case = format!("{width} pt, {side}, {style}, downloads {downloads}");
                let sidebar = browser.drawn(cx, "sidebar");
                let menu = browser
                    .bounds(cx, "app-menu")
                    .unwrap_or_else(|| panic!("{case}: the menu is drawn"));
                assert!(
                    menu.left() >= sidebar.left() && menu.right() <= sidebar.right(),
                    "{case}: {menu:?} inside {sidebar:?}"
                );
                for neighbour in ["profile-indicator", "downloads-button"] {
                    if let Some(other) = browser.bounds(cx, neighbour) {
                        assert!(
                            apart(menu, other),
                            "{case}: {neighbour} {other:?} clear of {menu:?}"
                        );
                    }
                }
                if downloads {
                    assert!(
                        browser.bounds(cx, "downloads-button").is_some(),
                        "{case}: downloads still show"
                    );
                }
            }
        }
    }
}

#[gpui::test]
fn linux_keyboard_opens_the_header_menu_under_its_button(cx: &mut TestAppContext) {
    use crate::msg::{MenuTarget, Msg};
    let _linux = DrawnAsLinux::on();
    let browser = Browser::open_on(cx, Platform::Linux);
    set(&browser, cx, "addressBar", "toolbar");
    for side in ["right", "left"] {
        set(&browser, cx, "sidebarSide", side);
        for style in ["hidden", "native"] {
            set(&browser, cx, "windowButtons", style);
            let button = browser.drawn(cx, "app-menu");
            browser.update(cx, |view, window, cx| window.focus(&view.focus, cx));
            cx.run_until_parked();
            assert!(
                browser.tab_to_app_menu(cx, "tab"),
                "{side} {style}: Tab reaches the menu"
            );
            browser.press_and_release(cx, "enter");
            let Some((MenuTarget::App, anchor)) = browser.view(cx, |view| view.ui.menu.clone())
            else {
                panic!("{side} {style}: Enter opens the menu");
            };
            assert!(
                (anchor.x - button.left()).abs() < gpui::px(1.0)
                    && (anchor.y - button.bottom()).abs() < gpui::px(1.0),
                "{side} {style}: the menu hangs from {button:?}, not {anchor:?}"
            );
            browser.update(cx, |view, window, cx| {
                view.handle(Msg::Menu(None), window, cx)
            });
            browser.redraw(cx);
        }
    }
}

#[gpui::test]
fn linux_hidden_sidebar_never_draws_a_floating_menu_button(cx: &mut TestAppContext) {
    let _linux = DrawnAsLinux::on();
    for address_bar in ["sidebar", "toolbar"] {
        let browser = Browser::open(cx);
        browser.new_tab(cx, "https://example.com/");
        set(&browser, cx, "addressBar", address_bar);
        browser.update(cx, |view, window, cx| {
            view.handle(crate::msg::Msg::command("toggleSidebar"), window, cx);
            view.snap_dock(0.0);
        });
        browser.redraw(cx);

        for style in ["hidden", "trafficLights", "native"] {
            set(&browser, cx, "windowButtons", style);
            let row = Row {
                browser: &browser,
                case: format!("hidden sidebar, {address_bar}, {style}"),
            };
            row.absent(cx, &LIGHTS);
            match (address_bar, style) {
                ("toolbar", "native") => {
                    row.absent(cx, &["caption-corner-plate"]);
                    row.left_to_right(
                        cx,
                        &[
                            "app-menu",
                            "caption-minimize",
                            "caption-maximize",
                            "caption-close",
                        ],
                    );
                    let hidden_corner = row.at(cx, "caption-corner");
                    browser.update(cx, |view, _, _| view.peek.snap(1.0));
                    browser.redraw(cx);
                    assert_eq!(
                        row.at(cx, "caption-corner"),
                        hidden_corner,
                        "native toolbar corner stays steady when sidebar peeks"
                    );
                    browser.update(cx, |view, _, _| view.peek.snap(0.0));
                    browser.redraw(cx);
                }
                _ => {
                    row.absent(cx, &["app-menu"]);
                    row.absent(cx, &CAPTIONS);
                    row.absent(cx, &["caption-corner", "caption-corner-plate"]);
                }
            }

            if address_bar == "sidebar" || style != "native" {
                browser.update(cx, |view, _, _| view.peek.snap(1.0));
                browser.redraw(cx);
                let sidebar = row.at(cx, "peek-sidebar");
                let menu = row.at(cx, "app-menu");
                assert!(
                    sidebar.contains(&menu.center()),
                    "{}: peeking restores app-menu inside the sidebar",
                    row.case
                );
                if style == "native" {
                    for selector in CAPTIONS {
                        assert!(
                            sidebar.contains(&row.at(cx, selector).center()),
                            "{}: peeking restores {selector} inside the sidebar",
                            row.case
                        );
                    }
                    row.absent(cx, &["caption-corner", "caption-corner-plate"]);
                }
                browser.update(cx, |view, _, _| view.peek.snap(0.0));
                browser.redraw(cx);
            }
        }
    }
}

#[gpui::test]
fn linux_hidden_top_strip_puts_menu_in_peek_not_floating_corner(cx: &mut TestAppContext) {
    use crate::msg::{MenuTarget, Msg};
    use crate::sidebar::motion_clock;
    use std::time::Duration;

    let _linux = DrawnAsLinux::on();
    let browser = Browser::open(cx);
    browser.new_tab(cx, "https://example.com/");
    set(&browser, cx, "tabLayout", "top");
    browser.update(cx, |view, window, cx| {
        view.handle(Msg::command("toggleSidebar"), window, cx);
        view.snap_dock(0.0);
    });
    browser.redraw(cx);

    motion_clock::step_by_hand();
    for style in ["hidden", "trafficLights", "native"] {
        set(&browser, cx, "windowButtons", style);
        crate::sidebar::tab_strip::reset_peek(&browser.window);
        browser.redraw(cx);

        let closed = Row {
            browser: &browser,
            case: format!("top strip hidden, {style}"),
        };
        closed.absent(cx, &["caption-corner-plate"]);
        if style == "native" {
            let menu = closed.at(cx, "app-menu");
            let mut visual = browser.visual(cx);
            visual.simulate_mouse_down(
                menu.center(),
                gpui::MouseButton::Right,
                gpui::Modifiers::none(),
            );
            visual.run_until_parked();
            assert_eq!(visual.take_window_menu(), None);
            assert_eq!(browser.view(cx, |view| view.ui.menu.clone()), None);
            closed.left_to_right(
                cx,
                &[
                    "app-menu",
                    "caption-minimize",
                    "caption-maximize",
                    "caption-close",
                ],
            );
        } else {
            closed.absent(cx, &["app-menu", "caption-corner"]);
            closed.absent(cx, &CAPTIONS);
            closed.absent(cx, &LIGHTS);
        }

        crate::sidebar::tab_strip::with_peek(&browser.window, |peek| {
            peek.out = true;
            peek.from = 0.0;
            peek.leave_at = None;
            peek.moved_at = Some(motion_clock::now());
        });
        motion_clock::advance(Duration::from_millis(400));
        browser.redraw(cx);

        let open = Row {
            browser: &browser,
            case: format!("top strip peek, {style}"),
        };
        let strip = open.at(cx, "strip-peek");
        let menu = open.at(cx, "app-menu");
        match style {
            "hidden" => {
                open.absent(cx, &CAPTIONS);
                open.absent(cx, &LIGHTS);
                assert!(
                    strip.contains(&menu.center()),
                    "{}: {menu:?} in {strip:?}",
                    open.case
                );
            }
            "trafficLights" => {
                open.absent(cx, &CAPTIONS);
                open.left_to_right(
                    cx,
                    &[
                        "traffic-light-close",
                        "traffic-light-minimize",
                        "traffic-light-zoom",
                        "app-menu",
                    ],
                );
                assert!(
                    strip.contains(&menu.center()),
                    "{}: {menu:?} in {strip:?}",
                    open.case
                );
            }
            _ => {
                let corner = open.at(cx, "caption-corner");
                assert!(
                    corner.contains(&menu.center()),
                    "{}: {menu:?} stays in {corner:?}",
                    open.case
                );
            }
        }
        let mut visual = browser.visual(cx);
        visual.simulate_mouse_down(
            menu.center(),
            gpui::MouseButton::Right,
            gpui::Modifiers::none(),
        );
        visual.run_until_parked();
        assert_eq!(visual.take_window_menu(), None);
        assert_eq!(
            browser.view(cx, |view| view.ui.menu.clone()),
            Some((MenuTarget::NewTab, menu.center())),
            "{}",
            open.case
        );
        browser.update(cx, |view, window, cx| {
            view.handle(Msg::Menu(None), window, cx)
        });
        browser.redraw(cx);
        browser.click(cx, "app-menu");
        assert!(
            matches!(
                browser.view(cx, |view| view.ui.menu.clone()),
                Some((MenuTarget::App, _))
            ),
            "{}: clicking app-menu opens the app menu",
            open.case
        );
        browser.update(cx, |view, window, cx| {
            view.handle(Msg::Menu(None), window, cx)
        });
        browser.redraw(cx);
    }
}

struct DesktopLayout;

impl DesktopLayout {
    fn of(left: &[gpui::WindowButton], right: &[gpui::WindowButton]) -> DesktopLayout {
        let side = |buttons: &[gpui::WindowButton]| {
            let mut slots = [None; gpui::MAX_BUTTONS_PER_SIDE];
            for (slot, button) in slots.iter_mut().zip(buttons) {
                *slot = Some(*button);
            }
            slots
        };
        crate::window::caption_buttons::lay_out_as(Some(Some(gpui::WindowButtonLayout {
            left: side(left),
            right: side(right),
        })));
        DesktopLayout
    }
}

impl Drop for DesktopLayout {
    fn drop(&mut self) {
        crate::window::caption_buttons::lay_out_as(None);
    }
}

struct SideCase {
    name: &'static str,
    left: &'static [gpui::WindowButton],
    right: &'static [gpui::WindowButton],
    leading: &'static [&'static str],
    trailing: &'static [&'static str],
}

const SIDE_CASES: [SideCase; 4] = {
    use gpui::WindowButton as B;
    [
        SideCase {
            name: "close,minimize:",
            left: &[B::Close, B::Minimize],
            right: &[],
            leading: &["caption-close", "caption-minimize"],
            trailing: &["app-menu"],
        },
        SideCase {
            name: ":close,maximize,minimize",
            left: &[],
            right: &[B::Close, B::Maximize, B::Minimize],
            leading: &[],
            trailing: &[
                "app-menu",
                "caption-close",
                "caption-maximize",
                "caption-minimize",
            ],
        },
        SideCase {
            name: "close:minimize,maximize",
            left: &[B::Close],
            right: &[B::Minimize, B::Maximize],
            leading: &["caption-close"],
            trailing: &["app-menu", "caption-minimize", "caption-maximize"],
        },
        SideCase {
            name: "appmenu:",
            left: &[],
            right: &[],
            leading: &[],
            trailing: &[],
        },
    ]
};

fn not_listed(case: &SideCase) -> Vec<&'static str> {
    CAPTIONS
        .into_iter()
        .filter(|selector| !case.leading.contains(selector) && !case.trailing.contains(selector))
        .collect()
}

#[gpui::test]
fn linux_native_buttons_take_the_desktop_side_and_order_in_every_layout(cx: &mut TestAppContext) {
    let _linux = DrawnAsLinux::on();
    let browser = Browser::open(cx);
    let tab = browser.new_tab(cx, "https://example.com/");
    let strip_tab: &'static str = Box::leak(format!("strip-tab:{tab}").into_boxed_str());
    set(&browser, cx, "windowButtons", "native");
    for (tabs, address) in [
        ("sidebar", "toolbar"),
        ("sidebar", "sidebar"),
        ("top", "toolbar"),
    ] {
        set(&browser, cx, "tabLayout", tabs);
        set(&browser, cx, "addressBar", address);
        for case in &SIDE_CASES {
            let _desktop = DesktopLayout::of(case.left, case.right);
            browser.redraw(cx);
            let row = Row {
                browser: &browser,
                case: format!("{tabs} tabs, address in the {address}, {}", case.name),
            };
            let middle = middle(&browser, cx);
            row.absent(cx, &LIGHTS);
            row.absent(cx, &not_listed(case));
            let arc = tabs == "sidebar" && address == "sidebar";
            if !case.leading.is_empty() {
                row.left_to_right(cx, case.leading);
                let last = row.at(cx, case.leading[case.leading.len() - 1]);
                let first = row.at(cx, case.leading[0]);
                assert!(
                    first.left() < gpui::px(20.0) && last.right() < middle,
                    "{}: the left group sits where the traffic lights do {first:?}..{last:?}",
                    row.case
                );
                let next = if arc {
                    Some(row.at(cx, case.trailing[0]))
                } else if tabs == "top" {
                    Some(row.at(cx, strip_tab))
                } else {
                    browser.bounds(cx, "profile-indicator")
                };
                if let Some(next) = next {
                    assert!(
                        last.right() <= next.left(),
                        "{}: {last:?} ends before {next:?}",
                        row.case
                    );
                }
                for selector in case.leading {
                    let button = row.at(cx, selector);
                    assert_eq!(
                        f32::from(button.size.width) / crate::scale::current(),
                        30.0,
                        "{}: {selector} keeps the native button size",
                        row.case
                    );
                }
            }
            if case.trailing.is_empty() {
                let menu = row.at(cx, "app-menu");
                assert!(
                    menu.left() > gpui::px(40.0),
                    "{}: the menu sits where Hidden puts it, never in the traffic-light slot {menu:?}",
                    row.case
                );
                continue;
            }
            row.left_to_right(cx, case.trailing);
            let first = row.at(cx, case.trailing[0]);
            let last = row.at(cx, case.trailing[case.trailing.len() - 1]);
            if arc && !case.leading.is_empty() {
                assert!(
                    sidebar_right(&browser, cx) - last.right() < gpui::px(16.0),
                    "{}: the right group ends the sidebar's caption row {last:?}",
                    row.case
                );
            } else if arc {
                assert!(first.left() < gpui::px(20.0), "{}: {first:?}", row.case);
            } else {
                let corner = row.at(cx, "caption-corner");
                assert!(
                    corner.left() > middle,
                    "{}: the right group sits at the top right {corner:?}",
                    row.case
                );
                for selector in case.trailing {
                    assert!(
                        corner.contains(&row.at(cx, selector).center()),
                        "{}: {selector} in the corner",
                        row.case
                    );
                }
            }
        }
    }
}

#[gpui::test]
fn linux_left_buttons_press_the_window_they_sit_in(cx: &mut TestAppContext) {
    use gpui::WindowButton as B;
    let _linux = DrawnAsLinux::on();
    let browser = Browser::open(cx);
    browser.new_tab(cx, "https://example.com/");
    set(&browser, cx, "windowButtons", "native");
    let _desktop = DesktopLayout::of(&[B::Maximize, B::Minimize], &[B::Close]);
    browser.redraw(cx);
    let (maximized, minimized) = window_state(&browser, cx);
    press(&browser, cx, "caption-maximize");
    let after = window_state(&browser, cx);
    assert_ne!(after.0, maximized, "maximize on the left zooms the window");
    press(&browser, cx, "caption-minimize");
    assert!(
        window_state(&browser, cx).1 > minimized,
        "minimize on the left minimizes the window"
    );
}

#[gpui::test]
fn linux_left_buttons_join_the_toolbar_corner_while_the_sidebar_is_hidden(cx: &mut TestAppContext) {
    use gpui::WindowButton as B;
    let _linux = DrawnAsLinux::on();
    let drawn = [
        "caption-close",
        "app-menu",
        "caption-minimize",
        "caption-maximize",
    ];
    let browser = Browser::open(cx);
    browser.new_tab(cx, "https://example.com/");
    set(&browser, cx, "addressBar", "toolbar");
    set(&browser, cx, "windowButtons", "native");
    browser.update(cx, |view, window, cx| {
        view.handle(crate::msg::Msg::command("toggleSidebar"), window, cx);
        view.snap_dock(0.0);
    });
    let _desktop = DesktopLayout::of(&[B::Close], &[B::Minimize, B::Maximize]);
    browser.redraw(cx);
    let row = Row {
        browser: &browser,
        case: "hidden sidebar, address in the toolbar, close:minimize,maximize".into(),
    };
    row.left_to_right(cx, &drawn);
    let corner = row.at(cx, "caption-corner");
    assert!(
        corner.left() > middle(&browser, cx),
        "{}: {corner:?}",
        row.case
    );
    for selector in drawn {
        assert!(
            corner.contains(&row.at(cx, selector).center()),
            "{}: {selector} stays reachable in the corner",
            row.case
        );
    }
}

#[gpui::test]
fn linux_profile_name_keeps_its_place_after_the_left_buttons_while_the_sidebar_slides(
    cx: &mut TestAppContext,
) {
    use gpui::WindowButton as B;
    let _linux = DrawnAsLinux::on();
    let browser = two_profiles(cx, "Personal");
    browser.new_tab(cx, "https://example.com/");
    set(&browser, cx, "addressBar", "toolbar");
    set(&browser, cx, "windowButtons", "native");
    let _desktop = DesktopLayout::of(&[B::Close, B::Minimize, B::Maximize], &[]);
    browser.redraw(cx);
    let offset = |browser: &Browser, cx: &mut TestAppContext| {
        let header = browser.drawn(cx, "sidebar-header");
        let name = browser
            .bounds(cx, "profile-indicator")
            .or_else(|| browser.bounds(cx, "profile-indicator-icon"))
            .expect("the profile name is drawn");
        name.left() - header.left()
    };
    let docked = offset(&browser, cx);
    let maximize = browser.drawn(cx, "caption-maximize");
    let name = browser
        .bounds(cx, "profile-indicator")
        .or_else(|| browser.bounds(cx, "profile-indicator-icon"))
        .expect("the profile name is drawn");
    assert!(
        maximize.right() <= name.left(),
        "{maximize:?} ends before {name:?}"
    );
    browser.update(cx, |view, _, _| view.snap_dock(0.05));
    browser.redraw(cx);
    assert!(
        browser.bounds(cx, "sidebar-header").is_some(),
        "the sidebar is still partly shown"
    );
    let sliding = offset(&browser, cx);
    assert!(
        (f32::from(sliding - docked)).abs() < 0.5,
        "the profile name holds its place mid-slide: {docked:?} then {sliding:?}"
    );
}

#[gpui::test]
fn linux_profile_name_clears_the_window_buttons_over_a_peeking_right_sidebar(
    cx: &mut TestAppContext,
) {
    use gpui::WindowButton as B;
    let _linux = DrawnAsLinux::on();
    let browser = two_profiles(cx, "Personal");
    browser.new_tab(cx, "https://example.com/");
    for (key, value) in [
        ("addressBar", "toolbar"),
        ("windowButtons", "native"),
        ("sidebarSide", "right"),
    ] {
        set(&browser, cx, key, value);
    }
    super::support::float_the_sidebar(&browser, cx);
    for downloads in [false, true] {
        if downloads {
            add_download(&browser, cx);
        }
        for (left, right) in [
            (&[][..], &[B::Minimize, B::Maximize, B::Close][..]),
            (&[B::Close][..], &[B::Minimize, B::Maximize][..]),
        ] {
            let _desktop = DesktopLayout::of(left, right);
            for width in [160.0, 190.0, 240.0, 400.0] {
                browser.patch(cx, SettingsPatch::new().set("sidebarWidth", width));
                browser.redraw(cx);
                let row = Row {
                    browser: &browser,
                    case: format!("{left:?}:{right:?}, {width} pt, downloads {downloads}"),
                };
                let sidebar = row.at(cx, "peek-sidebar");
                assert_eq!(sidebar.size.width, crate::scale::px(width), "{}", row.case);
                let corner = row.at(cx, "caption-corner");
                for selector in [
                    "profile-indicator",
                    "profile-indicator-icon",
                    "downloads-button",
                ] {
                    let Some(drawn) = browser.bounds(cx, selector) else {
                        continue;
                    };
                    if drawn.center().y > sidebar.center().y {
                        continue;
                    }
                    assert!(
                        drawn.left() >= sidebar.left() && drawn.right() <= corner.left(),
                        "{}: {selector} {drawn:?} between {sidebar:?} and {corner:?}",
                        row.case
                    );
                    assert!(
                        f32::from(drawn.center().y - corner.center().y).abs() < 0.5,
                        "{}: {selector} {drawn:?} level with {corner:?}",
                        row.case
                    );
                }
                if downloads {
                    row.at(cx, "downloads-button");
                }
                if width >= 400.0 || (width >= 240.0 && left.is_empty() && !downloads) {
                    row.at(cx, "profile-indicator");
                } else if width >= 240.0 || (width >= 190.0 && left.is_empty()) {
                    row.at(cx, "profile-indicator-icon");
                }
            }
        }
    }
}

#[gpui::test]
fn linux_narrow_sidebar_keeps_update_and_downloads_inside_beside_three_left_buttons(
    cx: &mut TestAppContext,
) {
    use gpui::WindowButton as B;
    let _linux = DrawnAsLinux::on();
    for side in ["left", "right"] {
        let browser = Browser::open(cx);
        browser.new_tab(cx, "https://example.com/");
        set(&browser, cx, "addressBar", "toolbar");
        set(&browser, cx, "windowButtons", "native");
        browser.patch(
            cx,
            SettingsPatch::new().set(
                "sidebarWidth",
                f64::from(ardia_theme::layout::SIDEBAR_MIN_WIDTH),
            ),
        );
        set(&browser, cx, "sidebarSide", side);
        add_download(&browser, cx);
        browser
            .host
            .set_pending_update(Some(crate::host::PendingUpdate::ready("0.2.51 Nightly 2")));
        let _desktop = DesktopLayout::of(&[B::Close, B::Minimize, B::Maximize], &[]);
        browser.redraw(cx);
        let case = format!("160 pt {side} sidebar, close,minimize,maximize:");
        let sidebar = browser.drawn(cx, "sidebar");
        assert_eq!(
            f32::from(sidebar.size.width) / crate::scale::current(),
            ardia_theme::layout::SIDEBAR_MIN_WIDTH,
            "{case}: the sidebar is at its narrowest"
        );
        let viewport = browser.update(cx, |_, window, _| window.viewport_size().width);
        let maximize = browser
            .bounds(cx, "caption-maximize")
            .unwrap_or_else(|| panic!("{case}: the left buttons are drawn"));
        assert!(
            sidebar.contains(&maximize.center()),
            "{case}: the left buttons sit in the sidebar {maximize:?} in {sidebar:?}"
        );
        for selector in ["update-button", "downloads-button"] {
            let action = browser
                .bounds(cx, selector)
                .unwrap_or_else(|| panic!("{case}: {selector} is still offered"));
            assert!(
                action.left() >= sidebar.left() && action.right() <= sidebar.right(),
                "{case}: {selector} {action:?} inside {sidebar:?}"
            );
            assert!(
                action.right() <= viewport,
                "{case}: {selector} {action:?} inside the window"
            );
            assert!(
                apart(action, maximize) || action.top() >= maximize.bottom(),
                "{case}: {selector} {action:?} clear of the left buttons {maximize:?}"
            );
        }
    }
}

fn server_decorations(window: gpui::AnyWindowHandle, cx: &mut TestAppContext) {
    cx.simulate_window_decorations_change(window, gpui::Decorations::Server);
    cx.run_until_parked();
    assert_eq!(decorations_of(window, cx), gpui::Decorations::Server);
}

const PLACED: [&str; 7] = [
    "app-menu",
    "arc-sidebar-toggle",
    "arc-back",
    "arc-reload",
    "sidebar-header",
    "caption-corner",
    "tab-strip",
];

fn placed(browser: &Browser, cx: &mut TestAppContext) -> Vec<Option<Bounds<Pixels>>> {
    PLACED
        .iter()
        .map(|selector| browser.bounds(cx, selector))
        .collect()
}

#[gpui::test]
fn linux_wayland_server_decorations_keep_the_selected_buttons_across_layouts(
    cx: &mut TestAppContext,
) {
    let _linux = DrawnAsLinux::on();
    let _clock = super::support::SteppedClock::start();
    let browser = Browser::open(cx);
    browser.new_tab(cx, "https://example.com/");
    let window = browser.handle.into();
    for (layout, address) in [
        ("sidebar", "sidebar"),
        ("sidebar", "toolbar"),
        ("top", "toolbar"),
    ] {
        set(&browser, cx, "tabLayout", layout);
        set(&browser, cx, "addressBar", address);
        for (style, shown, absent) in [
            ("native", &CAPTIONS, &LIGHTS),
            ("trafficLights", &LIGHTS, &CAPTIONS),
        ] {
            set(&browser, cx, "windowButtons", style);
            let row = Row {
                browser: &browser,
                case: format!("{layout} tabs, address in the {address}, {style}"),
            };
            let own = placed(&browser, cx);
            server_decorations(window, cx);
            row.left_to_right(cx, shown);
            row.absent(cx, absent);
            row.absent(cx, &["resize-edge-top"]);
            assert_eq!(placed(&browser, cx), own, "{}", row.case);

            browser.update(cx, |_, window, _| window.toggle_fullscreen());
            browser.redraw(cx);
            row.absent(cx, &CAPTIONS);
            row.absent(cx, &LIGHTS);
            browser.update(cx, |_, window, _| window.toggle_fullscreen());
            browser.redraw(cx);
            row.left_to_right(cx, shown);

            set(&browser, cx, "windowButtons", "hidden");
            assert_eq!(decorations_of(window, cx), gpui::Decorations::Server);
            row.absent(cx, &CAPTIONS);
            row.absent(cx, &LIGHTS);
            row.at(cx, "app-menu");
        }
    }
}

fn assert_window_buttons(window: gpui::AnyWindowHandle, cx: &mut TestAppContext, style: &str) {
    let mut visual = VisualTestContext::from_window(window, cx);
    visual.run_until_parked();
    for (selectors, visible) in [
        (CAPTIONS, style == "native"),
        (LIGHTS, style == "trafficLights"),
    ] {
        for selector in selectors {
            assert_eq!(
                visual.debug_bounds(selector).is_some(),
                visible,
                "{window:?}, {style}, {selector}"
            );
        }
    }
}

fn decorations_of(window: gpui::AnyWindowHandle, cx: &mut TestAppContext) -> gpui::Decorations {
    cx.update(|cx| window.with_view(cx, |_, window, _| window.window_decorations()))
}

fn outer_corners(window: gpui::AnyWindowHandle, cx: &mut TestAppContext) -> [f32; 4] {
    VisualTestContext::from_window(window, cx).update(|window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
        let scale = window.scale_factor();
        let r = window.rendered_scene().client_corner_radii;
        [r.top_left, r.top_right, r.bottom_right, r.bottom_left].map(|r| r.0 / scale)
    })
}

#[gpui::test]
fn linux_windows_draw_their_own_frame_unless_the_window_buttons_are_hidden(
    cx: &mut TestAppContext,
) {
    use std::sync::Arc;

    use ardia_state::windows::WindowKind;

    let _linux = DrawnAsLinux::on();
    let browser = Browser::open(cx);
    let shared: Arc<dyn UiHost> = browser.host.clone();
    let settings = cx
        .update(|cx| crate::open_settings_window(Arc::clone(&shared), cx))
        .expect("settings open");
    let id = browser
        .host
        .open_window(WindowKind::LittleArdia, Some("https://news.example/story"))
        .expect("a little window");
    let little = cx
        .update(|cx| {
            crate::open_little_ardia_window(
                shared,
                crate::OpenWindowTarget {
                    window_id: id,
                    ..crate::OpenWindowTarget::default()
                },
                cx,
            )
        })
        .expect("little ardia opens");
    cx.run_until_parked();
    let own = gpui::Decorations::Client {
        tiling: gpui::Tiling::default(),
    };
    let windows = [
        ("browser", browser.handle.into()),
        ("Settings", settings),
        ("Little Ardia", little),
    ];
    for (style, wanted) in [
        ("native", own),
        ("hidden", gpui::Decorations::Server),
        ("trafficLights", own),
    ] {
        set(&browser, cx, "windowButtons", style);
        cx.run_until_parked();
        for (name, window) in windows {
            assert_eq!(decorations_of(window, cx), wanted, "{name}, {style}");
            assert_eq!(
                outer_corners(window, cx),
                if wanted == own { [16.; 4] } else { [0.; 4] },
                "{name}, {style}"
            );
            let mut visual = VisualTestContext::from_window(window, cx);
            visual.run_until_parked();
            assert_eq!(
                visual.debug_bounds("resize-edge-bottom-right").is_some(),
                wanted == own,
                "{name}, {style}: resize edges only on its own frame"
            );
            assert_window_buttons(window, cx, style);
            if wanted == own {
                server_decorations(window, cx);
                assert_window_buttons(window, cx, style);
                cx.simulate_window_decorations_change(window, own);
                assert_window_buttons(window, cx, style);
            }
        }
    }
}

#[gpui::test]
fn linux_corners_follow_tiling_maximize_and_fullscreen(cx: &mut TestAppContext) {
    let _linux = DrawnAsLinux::on();
    let browser = Browser::open(cx);
    let window = browser.handle.into();
    for right in [true, false] {
        cx.simulate_window_decorations_change(
            window,
            gpui::Decorations::Client {
                tiling: gpui::Tiling {
                    right,
                    ..Default::default()
                },
            },
        );
        let edge = if right { 0. } else { 16. };
        assert_eq!(outer_corners(window, cx), [16., edge, edge, 16.]);
    }
    for toggle in [gpui::Window::zoom_window, gpui::Window::toggle_fullscreen] {
        for expected in [0., 16.] {
            VisualTestContext::from_window(window, cx).update(|window, _| toggle(window));
            assert_eq!(outer_corners(window, cx), [expected; 4]);
        }
    }
    for (desktop, expected) in [("Hyprland", 0.), ("ubuntu:GNOME", 16.)] {
        crate::window::client_frame::run_on_desktop(desktop);
        assert_eq!(outer_corners(window, cx), [expected; 4], "{desktop}");
        assert!(
            VisualTestContext::from_window(window, cx)
                .debug_bounds("resize-edge-bottom-right")
                .is_some(),
            "{desktop}: the window still resizes from its corners"
        );
    }
}

#[gpui::test]
fn linux_native_content_clears_the_outer_curve_without_changing_the_page_frame(
    cx: &mut TestAppContext,
) {
    let _linux = DrawnAsLinux::on();
    let browser = Browser::open(cx);
    browser.host.set_native_views(
        browser.active(),
        Some(ardia_engine::NativeViewHandle(
            0x4210_0100 as *mut std::ffi::c_void,
        )),
        None,
    );
    for frame in [0, 4, 5, 9] {
        browser.patch(
            cx,
            SettingsPatch::new()
                .set("pageFrame", frame)
                .set("tabLayout", "top"),
        );
        browser.redraw(cx);
        browser.update(cx, |view, window, _| {
            let layout = view.chrome_layout().expect("layout");
            assert_eq!(layout.frame.inset, frame as f32);
            let scale = window.scale_factor();
            let bounds = window
                .rendered_scene()
                .attached_native_views()
                .next()
                .expect("native page")
                .bounds;
            let inset = frame.max(5) as f32;
            assert_eq!(bounds.left().0 / scale, inset);
            assert_eq!(layout.width - bounds.right().0 / scale, inset);
            assert_eq!(layout.height - bounds.bottom().0 / scale, inset);
        });
    }
}

#[gpui::test]
fn linux_frame_keeps_the_split_seam_and_tiled_edges_flush(cx: &mut TestAppContext) {
    let _linux = DrawnAsLinux::on();
    let _clock = super::support::SteppedClock::start();
    let browser = Browser::open(cx);
    let first = browser.active();
    let second = browser.new_tab(cx, "https://second.example");
    for (index, tab) in [first.clone(), second.clone()].into_iter().enumerate() {
        browser.host.set_native_views(
            tab,
            Some(ardia_engine::NativeViewHandle(
                (0x4210_0200 + index) as *mut std::ffi::c_void,
            )),
            None,
        );
    }
    browser.patch(
        cx,
        SettingsPatch::new()
            .set("pageFrame", 0)
            .set("tabLayout", "top")
            .set("interfaceScale", 1.1),
    );
    browser.split_tabs(
        cx,
        vec![first, second],
        ardia_state::model::Orientation::Horizontal,
    );
    cx.simulate_window_decorations_change(
        browser.handle.into(),
        gpui::Decorations::Client {
            tiling: gpui::Tiling {
                right: true,
                ..Default::default()
            },
        },
    );
    browser.settle_split_motion(cx);
    browser.update(cx, |view, window, _| {
        let mut panes = window
            .rendered_scene()
            .attached_native_views()
            .map(|view| view.bounds)
            .collect::<Vec<_>>();
        panes.sort_by(|a, b| a.left().0.total_cmp(&b.left().0));
        assert_eq!(panes.len(), 2);
        assert_eq!(panes[0].left().0, 5. * window.scale_factor());
        let gap = view.chrome_layout().expect("layout").frame.split_gap;
        let seam = panes[1].left().0 - panes[0].right().0;
        assert!((seam - gap * 1.1 * window.scale_factor()).abs() <= 1.);
        assert_eq!(
            panes[1].right().0,
            f32::from(window.viewport_size().width) * window.scale_factor()
        );
    });
}

const LIGHT_MARKS: [&str; 3] = [
    "traffic-light-close-mark",
    "traffic-light-minimize-mark",
    "traffic-light-zoom-mark",
];

fn assert_centered_light_marks(
    window: gpui::AnyWindowHandle,
    cx: &mut TestAppContext,
    expected_first: [f32; 2],
    case: &str,
) {
    let scale = crate::scale::current();
    let light_rim = crate::window::caption_buttons::LIGHT_RIM;
    let inner = LIGHT - 2.0 * light_rim;
    let mut visual = VisualTestContext::from_window(window, cx);
    visual.run_until_parked();
    let circles: Vec<_> = LIGHTS
        .iter()
        .map(|selector| {
            visual
                .debug_bounds(selector)
                .unwrap_or_else(|| panic!("{case}: {selector} is drawn"))
        })
        .collect();
    for (index, ((selector, mark_selector), circle)) in
        LIGHTS.iter().zip(LIGHT_MARKS).zip(&circles).enumerate()
    {
        let want_x = expected_first[0] + index as f32 * LIGHT_PITCH;
        let want_y = expected_first[1];
        let got_x = f32::from(circle.center().x) / scale;
        let got_y = f32::from(circle.center().y) / scale;
        assert!(
            (got_x - want_x).abs() <= 0.5 && (got_y - want_y).abs() <= 0.5,
            "{case}: {selector} center ({got_x}, {got_y}) != ({want_x}, {want_y})"
        );
        assert!(
            (f32::from(circle.size.width) / scale - LIGHT).abs() < 0.05
                && (f32::from(circle.size.height) / scale - LIGHT).abs() < 0.05,
            "{case}: {selector} size {circle:?}"
        );
        visual.simulate_mouse_move(circle.center(), None, gpui::Modifiers::none());
        visual.run_until_parked();
        let hovered_sprites: Vec<_> = visual.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
            let dpi = window.scale_factor();
            let left = f32::from(circle.left()) * dpi - 0.5;
            let right = f32::from(circle.right()) * dpi + 0.5;
            let top = f32::from(circle.top()) * dpi - 0.5;
            let bottom = f32::from(circle.bottom()) * dpi + 0.5;
            let cx_px = f32::from(circle.center().x) * dpi;
            let cy_px = f32::from(circle.center().y) * dpi;
            window
                .rendered_scene()
                .monochrome_sprites
                .iter()
                .filter(|sprite| {
                    let b = sprite.bounds;
                    sprite.color.a > 0.5
                        && b.center().x.0 >= left
                        && b.center().x.0 <= right
                        && b.center().y.0 >= top
                        && b.center().y.0 <= bottom
                })
                .map(|sprite| {
                    let b = sprite.bounds;
                    (
                        b.center().x.0 - cx_px,
                        b.center().y.0 - cy_px,
                        b.size.width.0,
                        b.size.height.0,
                    )
                })
                .collect()
        });
        assert_eq!(
            hovered_sprites.len(),
            1,
            "{case}: hovering {selector} paints one visible mark sprite: {hovered_sprites:?}"
        );
        let (dx, dy, sw, sh) = hovered_sprites[0];
        assert!(
            dx.abs() <= 0.5 && dy.abs() <= 0.5 && (sw - sh).abs() <= 0.5,
            "{case}: {selector} mark sprite offset=({dx}, {dy}) size=({sw}, {sh})"
        );
        let mark = visual
            .debug_bounds(mark_selector)
            .unwrap_or_else(|| panic!("{case}: {mark_selector} is drawn"));
        let mark_w = f32::from(mark.size.width) / scale;
        let mark_h = f32::from(mark.size.height) / scale;
        assert!(
            (mark_w - mark_h).abs() < 0.05 && mark_w <= inner + 0.01 && mark_w >= 6.0,
            "{case}: {mark_selector} size ({mark_w}, {mark_h}) fits inside {inner}"
        );
        assert!(
            (f32::from(mark.center().x - circle.center().x)).abs() < 0.05
                && (f32::from(mark.center().y - circle.center().y)).abs() < 0.05,
            "{case}: {mark_selector} {mark:?} not centered in {selector} {circle:?}"
        );
    }
    visual.simulate_mouse_move(
        gpui::point(gpui::px(500.0), gpui::px(500.0)),
        None,
        gpui::Modifiers::none(),
    );
    visual.run_until_parked();
    let unhovered_visible: usize = visual.update(|window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
        let dpi = window.scale_factor();
        circles
            .iter()
            .map(|circle| {
                let left = f32::from(circle.left()) * dpi - 0.5;
                let right = f32::from(circle.right()) * dpi + 0.5;
                let top = f32::from(circle.top()) * dpi - 0.5;
                let bottom = f32::from(circle.bottom()) * dpi + 0.5;
                window
                    .rendered_scene()
                    .monochrome_sprites
                    .iter()
                    .filter(|sprite| {
                        let b = sprite.bounds;
                        sprite.color.a > 0.01
                            && b.center().x.0 >= left
                            && b.center().x.0 <= right
                            && b.center().y.0 >= top
                            && b.center().y.0 <= bottom
                    })
                    .count()
            })
            .sum()
    });
    assert_eq!(
        unhovered_visible, 0,
        "{case}: unhovered traffic lights hide their marks"
    );
}

#[gpui::test]
fn linux_traffic_lights_and_hover_marks_center_across_layouts(cx: &mut TestAppContext) {
    use ardia_theme::layout::{CARD_INSET, lights};

    let _linux = DrawnAsLinux::on();
    let browser = Browser::open(cx);
    browser.new_tab(cx, "https://example.com/");
    set(&browser, cx, "windowButtons", "trafficLights");

    for (appearance, minimalism, compact, scale) in [
        ("light", false, false, 1.0),
        ("dark", true, false, 1.0),
        ("dark", false, true, 1.25),
    ] {
        browser.patch(
            cx,
            SettingsPatch::new()
                .set("appearance", appearance)
                .set("minimalismMode", minimalism)
                .set("compactToolbar", compact)
                .set("interfaceScale", scale),
        );
        browser.redraw(cx);

        let sidebar_toolbar_center = if minimalism {
            lights::ARC_CENTER
        } else {
            lights::center(CARD_INSET, compact)
        };
        for (tab_layout, address_bar, expected) in [
            ("sidebar", "toolbar", sidebar_toolbar_center),
            ("sidebar", "sidebar", lights::ARC_CENTER),
            ("top", "toolbar", lights::TOP_STRIP_CENTER),
        ] {
            set(&browser, cx, "tabLayout", tab_layout);
            set(&browser, cx, "addressBar", address_bar);
            let case = format!(
                "docked {tab_layout}/{address_bar} {appearance} min={minimalism} compact={compact} scale={scale}"
            );
            assert_centered_light_marks(browser.handle.into(), cx, expected, &case);
        }
    }

    browser.patch(
        cx,
        SettingsPatch::new()
            .set("appearance", "dark")
            .set("minimalismMode", false)
            .set("compactToolbar", false)
            .set("interfaceScale", 1.0),
    );
    set(&browser, cx, "tabLayout", "sidebar");
    browser.update(cx, |view, window, cx| {
        view.handle(crate::msg::Msg::command("toggleSidebar"), window, cx);
        view.snap_dock(0.0);
        view.peek.snap(1.0);
    });
    browser.redraw(cx);

    for (address_bar, local_expected) in [
        ("toolbar", lights::center(CARD_INSET, false)),
        ("sidebar", lights::ARC_CENTER),
    ] {
        set(&browser, cx, "addressBar", address_bar);
        let peek = browser.drawn(cx, "peek-sidebar");
        let scale = crate::scale::current();
        let expected = [
            f32::from(peek.left()) / scale + local_expected[0],
            f32::from(peek.top()) / scale + local_expected[1],
        ];
        assert_centered_light_marks(
            browser.handle.into(),
            cx,
            expected,
            &format!("floating sidebar/{address_bar}"),
        );
    }
}

#[gpui::test]
fn linux_traffic_light_marks_center_in_settings_and_little_ardia(cx: &mut TestAppContext) {
    use ardia_state::windows::WindowKind;
    use ardia_theme::layout::lights;
    use std::sync::Arc;

    let _linux = DrawnAsLinux::on();
    let browser = Browser::open(cx);
    set(&browser, cx, "windowButtons", "trafficLights");
    let shared: Arc<dyn UiHost> = browser.host.clone();
    let settings = cx
        .update(|cx| crate::open_settings_window(Arc::clone(&shared), cx))
        .expect("settings open");
    let id = browser
        .host
        .open_window(WindowKind::LittleArdia, Some("https://news.example/story"))
        .expect("little ardia");
    let little = cx
        .update(|cx| {
            crate::open_little_ardia_window(
                shared,
                crate::OpenWindowTarget {
                    window_id: id,
                    ..crate::OpenWindowTarget::default()
                },
                cx,
            )
        })
        .expect("little ardia opens");
    cx.run_until_parked();
    assert_centered_light_marks(settings, cx, lights::SETTINGS_CENTER, "Settings");
    assert_centered_light_marks(little, cx, lights::LITTLE_ARDIA_CENTER, "Little Ardia");
}

#[gpui::test]
fn settings_search_rises_into_the_toolbar_row_only_where_no_window_buttons_sit(
    cx: &mut TestAppContext,
) {
    let sharing = super::usage_sharing::sharing_on("settings-search-row");
    let _linux = DrawnAsLinux::on();
    let (host, settings) = super::support::open_settings(cx);
    let window: gpui::AnyWindowHandle = settings.into();
    let place = |cx: &mut TestAppContext| {
        let mut visual = VisualTestContext::from_window(window, cx);
        visual.run_until_parked();
        let search = visual.debug_bounds("settings-search").expect("search");
        let back = visual.debug_bounds("settings-back").expect("back");
        (search, back)
    };
    let (search, _) = place(cx);
    assert_window_buttons(window, cx, "native");
    assert!(search.top() >= gpui::px(crate::settings::TITLEBAR));

    host.dispatch(Action::UpdateSettings {
        patch: SettingsPatch::new().set("windowButtons", "hidden"),
        from_sync: false,
    });
    cx.run_until_parked();
    assert_eq!(decorations_of(window, cx), gpui::Decorations::Server);
    assert_window_buttons(window, cx, "hidden");
    let (search, back) = place(cx);
    assert_eq!(search.center().y, back.center().y);
    let _ = sharing.taken();
    let mut visual = VisualTestContext::from_window(window, cx);
    visual.simulate_click(search.center(), gpui::Modifiers::none());
    visual.run_until_parked();
    assert!(!sharing.taken().contains_key("window_drags_native"));
    assert!(
        settings
            .update(cx, |view, window, cx| view
                .search
                .read(cx)
                .is_focused(window))
            .expect("settings stays open")
    );

    draw_as(Some(Platform::Mac));
    settings.with_view(cx, |_, window, _| window.refresh());
    let (search, _) = place(cx);
    assert!(search.top() >= gpui::px(crate::settings::TITLEBAR));
}

fn check_mac_header(
    row: &Row<'_>,
    cx: &mut TestAppContext,
    arc: bool,
    right: bool,
    width: i32,
    scale: f32,
    show_sidebar_button: bool,
) {
    use ardia_theme::layout::{lights, sidebar};
    use gpui::{point, px};

    let header = row.at(cx, "sidebar-header");
    let origin = row.browser.view(cx, |v| v.backdrop().lights()).unwrap();
    let in_toolbar = !arc && right;
    let base = if in_toolbar {
        point(px(0.), px(0.))
    } else {
        header.origin
    };
    let [x, y] = if arc {
        lights::ARC_CENTER
    } else {
        lights::CENTER
    };
    let close = origin + point(px(LIGHT / 2.), px(LIGHT / 2.));
    assert!(
        (close.x - base.x - px(x * scale)).abs() < px(1.),
        "{} {close:?} {base:?}",
        row.case
    );
    assert!(
        (close.y - base.y - px(y * scale)).abs() < px(1.),
        "{}",
        row.case
    );
    let end = origin.x + px(2. * LIGHT_PITCH + LIGHT);
    if arc {
        assert!(
            (header.size.height - px(sidebar::HEADER * scale)).abs() < px(1.),
            "{}: header grew past single row: {header:?}",
            row.case
        );
        let address = row.at(cx, "arc-address");
        assert!(
            (address.top() - header.bottom()).abs() < px(1.),
            "{}: address bar dropped below single header row: {address:?} {header:?}",
            row.case
        );
        if show_sidebar_button {
            row.at(cx, "arc-sidebar-toggle");
        } else {
            row.absent(cx, &["arc-sidebar-toggle"]);
        }
        let controls = [
            "arc-sidebar-toggle",
            "arc-back",
            "arc-forward",
            "arc-reload",
        ];
        let shown: Vec<&'static str> = controls
            .into_iter()
            .filter(|selector| row.browser.bounds(cx, selector).is_some())
            .collect();
        assert!(!shown.is_empty(), "{}: expected header controls", row.case);
        if !show_sidebar_button || scale >= 1.0 {
            assert!(
                shown.contains(&"arc-reload"),
                "{}: reload missing: {shown:?}",
                row.case
            );
        }
        if width == 220 && (scale - 1.0).abs() < 0.01 {
            for selector in NAV {
                assert!(
                    shown.contains(&selector),
                    "{}: {selector} missing at 220pt 1.0x: {shown:?}",
                    row.case
                );
            }
        }
        let row_y = row.left_to_right(cx, &shown);
        assert!(
            (row_y - close.y).abs() < px(1.),
            "{}: nav row {row_y:?} misaligned with traffic lights {close:?}",
            row.case
        );
        for selector in &shown {
            let bounds = row.at(cx, selector);
            assert!(
                bounds.left() >= end + px(3.),
                "{}: {selector} {bounds:?} overlaps traffic lights end {end:?}",
                row.case
            );
            assert!(
                bounds.right() <= header.right(),
                "{}: {selector} {bounds:?} overflows {header:?}",
                row.case
            );
        }
    } else if in_toolbar {
        assert!(header.size.height < px(12.), "{}", row.case);
        if show_sidebar_button {
            assert!(
                row.at(cx, "toolbar-sidebar").left() >= end + px(3.),
                "{}",
                row.case
            );
        } else {
            row.absent(cx, &["toolbar-sidebar"]);
        }
        assert!(
            row.at(cx, "toolbar-back").left() >= end + px(3.),
            "{}",
            row.case
        );
    }
}

#[gpui::test]
fn mac_window_buttons_clear_navigation_at_each_sidebar_width_and_scale(cx: &mut TestAppContext) {
    use super::support::{apply_settings_and_redraw, float_the_sidebar};

    draw_as(Some(Platform::Mac));
    let browser = Browser::open(cx);
    browser.new_tab(cx, "https://example.com/");
    for floating in [false, true] {
        if floating {
            float_the_sidebar(&browser, cx);
        }
        for (side, address) in [
            ("right", "toolbar"),
            ("right", "sidebar"),
            ("left", "sidebar"),
            ("left", "toolbar"),
        ] {
            for show_sidebar_button in [true, false] {
                for width in [160, 190, 220, 224, 240, 400] {
                    for scale in [1.0, 0.9, 1.1, 0.8] {
                        let patch = SettingsPatch::new()
                            .set("sidebarSide", side)
                            .set("addressBar", address)
                            .set("sidebarWidth", width)
                            .set("interfaceScale", scale)
                            .set("showSidebarButton", show_sidebar_button);
                        apply_settings_and_redraw(&browser, cx, patch);
                        let row = Row {
                            browser: &browser,
                            case: format!(
                                "{side} {address} {width} {scale} floating={floating} toggle={show_sidebar_button}"
                            ),
                        };
                        assert_eq!(browser.state().settings.interface_scale, scale);
                        check_mac_header(
                            &row,
                            cx,
                            address == "sidebar",
                            side == "right",
                            width,
                            scale as f32,
                            show_sidebar_button,
                        );
                    }
                }
            }
        }
    }
    draw_as(None);
    crate::scale::set(1.0);
}

const ON_THE_PAGE_NEVER: [&str; 10] = [
    "caption-corner",
    "caption-corner-plate",
    "app-menu",
    "caption-minimize",
    "caption-maximize",
    "caption-restore",
    "caption-close",
    "traffic-light-close",
    "traffic-light-minimize",
    "traffic-light-zoom",
];

fn page_rect(browser: &Browser, cx: &mut TestAppContext) -> Bounds<Pixels> {
    let page = browser
        .view(cx, |view| view.layout.map(|layout| layout.page()))
        .expect("the window is laid out");
    let scale = crate::scale::current();
    Bounds::new(
        gpui::point(gpui::px(page.x * scale), gpui::px(page.y * scale)),
        gpui::size(gpui::px(page.w * scale), gpui::px(page.h * scale)),
    )
}

fn overlap(a: Bounds<Pixels>, b: Bounds<Pixels>) -> bool {
    let shared = a.intersect(&b);
    shared.size.width > gpui::px(0.5) && shared.size.height > gpui::px(0.5)
}

fn inside(inner: Bounds<Pixels>, outer: Bounds<Pixels>) -> bool {
    let epsilon = gpui::px(0.5);
    inner.left() >= outer.left() - epsilon
        && inner.top() >= outer.top() - epsilon
        && inner.right() <= outer.right() + epsilon
        && inner.bottom() <= outer.bottom() + epsilon
}

fn with_a_native_page(browser: &Browser) {
    browser.host.set_native_views(
        browser.active(),
        Some(ardia_engine::NativeViewHandle(
            0x4200_0200 as *mut std::ffi::c_void,
        )),
        None,
    );
}

fn assert_off_the_page(browser: &Browser, cx: &mut TestAppContext, case: &str) {
    let page = page_rect(browser, cx);
    for group in ["caption-corner", "caption-corner-plate", "window-controls"] {
        if let Some(drawn) = browser.bounds(cx, group) {
            assert!(
                !overlap(drawn, page),
                "{case}: {group} {drawn:?} reaches the web page {page:?}"
            );
        }
    }
    for selector in ON_THE_PAGE_NEVER {
        let Some(drawn) = browser.bounds(cx, selector) else {
            continue;
        };
        if !overlap(drawn, page) {
            continue;
        }
        let shared = drawn.intersect(&page);
        let probe = shared.center();
        assert!(
            cx.hit_test_native_view(browser.handle.into(), probe)
                .is_some(),
            "{case}: {selector} {drawn:?} sits above the web page {page:?} at {probe:?}"
        );
    }
}

fn frame_decorations(window: gpui::AnyWindowHandle, cx: &mut TestAppContext, server: bool) {
    let decorations = if server {
        gpui::Decorations::Server
    } else {
        gpui::Decorations::Client {
            tiling: gpui::Tiling::default(),
        }
    };
    cx.simulate_window_decorations_change(window, decorations);
    cx.run_until_parked();
}

fn hide_sidebar(browser: &Browser, cx: &mut TestAppContext, hidden: bool) {
    dock_sidebar_at(browser, cx, hidden, if hidden { 0.0 } else { 1.0 });
}

fn dock_sidebar_at(browser: &Browser, cx: &mut TestAppContext, hidden: bool, dock: f32) {
    let auto_hides = browser.view(cx, |view| {
        view.state.auto_hides_tabs(view.window_id.as_str())
    });
    browser.update(cx, |view, window, cx| {
        if auto_hides != hidden {
            view.handle(crate::msg::Msg::command("toggleSidebar"), window, cx);
        }
        view.snap_dock(dock);
    });
    browser.redraw(cx);
}

const SLIDING_DOCK: [f32; 7] = [1.0, 0.95, 0.75, 0.5, 0.25, 0.05, 0.0];

type ButtonSides = (&'static [gpui::WindowButton], &'static [gpui::WindowButton]);

const DESKTOP_LAYOUTS: [(&str, Option<ButtonSides>); 7] = {
    use gpui::WindowButton as B;
    [
        ("GNOME appmenu:close", Some((&[], &[B::Close]))),
        (
            "KDE, Cinnamon, Xfce :minimize,maximize,close",
            Some((&[], &[B::Minimize, B::Maximize, B::Close])),
        ),
        (
            "elementary, Pantheon close,minimize,maximize:",
            Some((&[B::Close, B::Minimize, B::Maximize], &[])),
        ),
        (
            "split close:minimize,maximize",
            Some((&[B::Close], &[B::Minimize, B::Maximize])),
        ),
        (
            "reversed :close,maximize,minimize",
            Some((&[], &[B::Close, B::Maximize, B::Minimize])),
        ),
        ("no buttons appmenu:", Some((&[], &[]))),
        ("unknown layout (tiling WMs, no portal)", None),
    ]
};

fn desktop_layout(layout: Option<ButtonSides>) -> Option<DesktopLayout> {
    layout.map(|(left, right)| DesktopLayout::of(left, right))
}

#[gpui::test]
fn linux_window_buttons_never_sit_on_the_page_on_any_desktop(cx: &mut TestAppContext) {
    let _linux = DrawnAsLinux::on();
    let browser = Browser::open(cx);
    browser.new_tab(cx, "https://example.com/");
    with_a_native_page(&browser);
    for (desktop, layout) in DESKTOP_LAYOUTS {
        let _desktop = desktop_layout(layout);
        for (style, server_frame) in [
            ("native", false),
            ("trafficLights", false),
            ("hidden", false),
            ("native", true),
        ] {
            set(&browser, cx, "windowButtons", style);
            frame_decorations(browser.handle.into(), cx, server_frame);
            for (tabs, address) in [
                ("sidebar", "sidebar"),
                ("sidebar", "toolbar"),
                ("top", "toolbar"),
            ] {
                set(&browser, cx, "tabLayout", tabs);
                set(&browser, cx, "addressBar", address);
                for side in ["left", "right"] {
                    set(&browser, cx, "sidebarSide", side);
                    for compact in ["false", "true"] {
                        set(&browser, cx, "compactToolbar", compact);
                        for (hidden, dock) in SLIDING_DOCK
                            .into_iter()
                            .map(|dock| (dock < 1.0, dock))
                            .chain(
                                SLIDING_DOCK
                                    .into_iter()
                                    .rev()
                                    .map(|dock| (dock <= 0.0, dock)),
                            )
                        {
                            dock_sidebar_at(&browser, cx, hidden, dock);
                            let case = format!(
                                "{desktop}, {style}, server frame {server_frame}, {tabs} tabs, \
                                 address in the {address}, sidebar on the {side}, \
                                 compact {compact}, sidebar hidden {hidden} at dock {dock}"
                            );
                            assert_off_the_page(&browser, cx, &case);
                        }
                    }
                }
            }
        }
    }
    frame_decorations(browser.handle.into(), cx, false);
}

const BESIDE_THE_CARD: [&str; 5] = [
    "extension-side-panel",
    "dock-rail-left",
    "dock-rail-right",
    "dock-rail-top",
    "dock-rail-bottom",
];

fn assert_off_panels_and_rails(browser: &Browser, cx: &mut TestAppContext, case: &str) {
    let page = page_rect(browser, cx);
    let in_strip = browser.view(cx, |view| view.layout.is_some_and(|l| corner_in_strip(&l)));
    let mut visual = VisualTestContext::from_window(browser.handle.into(), cx);
    visual.run_until_parked();
    let groups: Vec<(&str, Bounds<Pixels>)> = WINDOW_BUTTON_GROUPS
        .into_iter()
        .filter_map(|group| visual.debug_bounds(group).map(|at| (group, at)))
        .filter(|(group, at)| {
            *group == "window-controls" || (!in_strip && at.size.width <= page.size.width)
        })
        .collect();
    if let Some((_, controls)) = groups.iter().find(|(group, _)| *group == "window-controls") {
        assert!(
            !overlap(*controls, page),
            "{case}: the window buttons' clip {controls:?} reaches the web page {page:?}"
        );
    }
    let shown: Vec<(&str, Bounds<Pixels>)> = ON_THE_PAGE_NEVER
        .into_iter()
        .filter_map(|selector| visual.debug_bounds(selector).map(|at| (selector, at)))
        .flat_map(|(selector, at)| {
            groups
                .iter()
                .filter(move |(_, group)| overlap(at, *group))
                .map(move |(_, group)| (selector, at.intersect(group)))
        })
        .collect();
    for panel in BESIDE_THE_CARD {
        let Some(covering) = visual.debug_bounds(panel) else {
            continue;
        };
        for (group, at) in &groups {
            assert!(
                !overlap(*at, covering),
                "{case}: {group} {at:?} reaches the {panel} {covering:?}"
            );
        }
        for (selector, at) in &shown {
            assert!(
                !overlap(*at, covering),
                "{case}: {selector} {at:?} sits on the {panel} {covering:?}"
            );
        }
    }
}

const WINDOW_BUTTON_GROUPS: [&str; 3] =
    ["window-controls", "caption-corner", "caption-corner-plate"];

#[gpui::test]
fn linux_window_buttons_never_sit_on_a_side_panel_or_dock_rail(cx: &mut TestAppContext) {
    use ardia_state::docks::DockEdge;
    let _linux = DrawnAsLinux::on();
    let _clock = super::support::SteppedClock::start();
    let browser = Browser::open(cx);
    browser.new_tab(cx, "https://example.com/");
    with_a_native_page(&browser);
    let covers: [(&str, bool, &[DockEdge]); 5] = [
        ("side panel", true, &[]),
        ("left rail", false, &[DockEdge::Left]),
        ("right rail", false, &[DockEdge::Right]),
        ("top rail", false, &[DockEdge::Top]),
        (
            "side panel and every rail",
            true,
            &[
                DockEdge::Left,
                DockEdge::Right,
                DockEdge::Top,
                DockEdge::Bottom,
            ],
        ),
    ];
    for (cover, side_panel, edges) in covers {
        if side_panel {
            browser.host.set_side_panel(
                browser.window.clone(),
                Some(crate::host_data::SidePanelView {
                    extension_id: "a".into(),
                    title: "Alpha".into(),
                    icon: None,
                    view: None,
                    opened: 0,
                }),
            );
        }
        let rails: Vec<_> = edges
            .iter()
            .map(|edge| {
                super::interactive_motion::open_dock(&browser, *edge, edge.as_str(), 220.0, cx)
            })
            .collect();
        for _ in 0..4 {
            crate::sidebar::motion_clock::advance(std::time::Duration::from_millis(400));
            cx.executor()
                .advance_clock(std::time::Duration::from_millis(400));
            browser.redraw(cx);
        }
        if side_panel {
            browser.drawn(cx, "extension-side-panel");
        }
        for edge in edges.iter() {
            assert!(
                browser
                    .view(cx, |view| view.layout)
                    .is_some_and(|layout| layout.card != layout.unreserved_card),
                "{cover}: the {} rail takes room from the card",
                edge.as_str()
            );
        }
        for (desktop, layout) in [DESKTOP_LAYOUTS[1], DESKTOP_LAYOUTS[2]] {
            let _desktop = desktop_layout(layout);
            for style in ["native", "trafficLights", "hidden"] {
                set(&browser, cx, "windowButtons", style);
                for (tabs, address) in [
                    ("sidebar", "sidebar"),
                    ("sidebar", "toolbar"),
                    ("top", "toolbar"),
                ] {
                    set(&browser, cx, "tabLayout", tabs);
                    set(&browser, cx, "addressBar", address);
                    for side in ["left", "right"] {
                        set(&browser, cx, "sidebarSide", side);
                        for width in [1500.0, 820.0] {
                            cx.simulate_window_resize(
                                browser.handle.into(),
                                gpui::size(gpui::px(width), gpui::px(900.0)),
                            );
                            for (hidden, dock) in (0..=10)
                                .rev()
                                .map(|step| step as f32 / 10.0)
                                .map(|dock| (dock < 1.0, dock))
                                .chain(
                                    (0..=10)
                                        .map(|step| step as f32 / 10.0)
                                        .map(|dock| (dock <= 0.0, dock)),
                                )
                            {
                                dock_sidebar_at(&browser, cx, hidden, dock);
                                let case = format!(
                                    "{cover}, {desktop}, {style}, {tabs} tabs, address in the \
                                     {address}, sidebar on the {side}, {width} wide, sidebar \
                                     hidden {hidden} at dock {dock}"
                                );
                                assert_off_panels_and_rails(&browser, cx, &case);
                            }
                        }
                    }
                }
            }
        }
        browser.host.set_side_panel(browser.window.clone(), None);
        for rail in rails {
            cx.update(|cx| rail.dispose(cx));
        }
        browser.redraw(cx);
    }
}

#[gpui::test]
fn linux_window_buttons_leave_the_page_with_an_auto_hiding_toolbar(cx: &mut TestAppContext) {
    use crate::content::auto_hide::{GLIDE, PEEK_DELAY, UNPEEK_DELAY, with_motion};
    use crate::sidebar::motion_clock;
    let _linux = DrawnAsLinux::on();
    let _clock = super::support::SteppedClock::start();
    for (desktop, layout) in DESKTOP_LAYOUTS {
        let _desktop = desktop_layout(layout);
        for (tabs, hidden) in [("sidebar", false), ("sidebar", true), ("top", true)] {
            for (compact, scale, side_panel) in
                [(false, 1.0, false), (true, 1.0, false), (false, 1.25, true)]
            {
                let browser = Browser::open(cx);
                let tab = browser.active();
                browser.patch(
                    cx,
                    SettingsPatch::new()
                        .set("windowButtons", "native")
                        .set("addressBar", "toolbar")
                        .set("tabLayout", tabs)
                        .set("compactToolbar", compact)
                        .set("interfaceScale", scale)
                        .set("hideToolbarWhileScrolling", true),
                );
                if side_panel {
                    browser.host.set_side_panel(
                        browser.window.clone(),
                        Some(crate::host_data::SidePanelView {
                            extension_id: "a".into(),
                            title: "Alpha".into(),
                            icon: None,
                            view: None,
                            opened: 0,
                        }),
                    );
                    browser.redraw(cx);
                }
                hide_sidebar(&browser, cx, hidden);
                let case = format!(
                    "{desktop}, {tabs} tabs, sidebar hidden {hidden}, compact {compact}, scale {scale}, side panel {side_panel}"
                );
                assert_off_the_page(&browser, cx, &format!("{case}, toolbar shown"));
                let cornered = browser.bounds(cx, "caption-corner").is_some();
                browser.host.scroll_toolbar_down(&tab);
                browser.redraw(cx);
                for step in 1..=8 {
                    motion_clock::advance(GLIDE / 8);
                    browser.redraw(cx);
                    assert_off_the_page(&browser, cx, &format!("{case}, collapsing {step}/8"));
                }
                assert!(browser.bounds(cx, "toolbar").is_none(), "{case}");
                let strip = browser.drawn(cx, "toolbar-collapsed");
                browser.visual(cx).simulate_mouse_move(
                    gpui::point(strip.right() - gpui::px(10.0), strip.top() + gpui::px(5.0)),
                    None,
                    gpui::Modifiers::none(),
                );
                motion_clock::advance(PEEK_DELAY);
                browser.redraw(cx);
                assert!(with_motion(&browser.window, |motion| motion.peek), "{case}");
                let peeking = browser.drawn(cx, "toolbar");
                let held = with_motion(&browser.window, |motion| motion.bar)
                    .expect("the collapsed toolbar records where it is drawn");
                let scale = crate::scale::current();
                let held = Bounds::new(
                    gpui::point(gpui::px(held.x * scale), gpui::px(held.y * scale)),
                    gpui::size(gpui::px(held.w * scale), gpui::px(held.h * scale)),
                );
                assert!(
                    inside(peeking, held) && inside(held, peeking),
                    "{case}: the peek holds over the drawn toolbar {peeking:?}, not {held:?}"
                );
                let page = page_rect(&browser, cx);
                for selector in ON_THE_PAGE_NEVER {
                    if let Some(drawn) = browser.bounds(cx, selector) {
                        let on_the_toolbar = peeking.contains(&drawn.origin)
                            && drawn.bottom() <= peeking.bottom() + gpui::px(0.5);
                        assert!(
                            on_the_toolbar || !overlap(drawn, page),
                            "{case}, peeking: {selector} {drawn:?} sits on the page {page:?} \
                             outside the toolbar {peeking:?}"
                        );
                    }
                }
                let peek_corner = browser.bounds(cx, "caption-corner");
                assert_eq!(
                    peek_corner.is_some(),
                    cornered,
                    "{case}: the toolbar's peek brings back the corner it had"
                );
                if let Some(corner) = peek_corner {
                    browser.visual(cx).simulate_mouse_move(
                        gpui::point(corner.right() - gpui::px(10.0), corner.center().y),
                        None,
                        gpui::Modifiers::none(),
                    );
                    browser.redraw(cx);
                    motion_clock::advance(UNPEEK_DELAY * 3);
                    browser.redraw(cx);
                    assert!(
                        with_motion(&browser.window, |motion| motion.peek),
                        "{case}: the peek holds while the pointer is on its window buttons"
                    );
                    assert_eq!(
                        browser.bounds(cx, "caption-corner"),
                        Some(corner),
                        "{case}: the window buttons stay under the pointer"
                    );
                    let page = page_rect(&browser, cx);
                    browser.visual(cx).simulate_mouse_move(
                        page.center(),
                        None,
                        gpui::Modifiers::none(),
                    );
                    browser.redraw(cx);
                    assert!(
                        with_motion(&browser.window, |motion| motion.peek
                            && motion.running(motion_clock::now())),
                        "{case}: one frame after the pointer leaves the bar the peek is on its way out"
                    );
                    let held = gpui::point(corner.right() - gpui::px(10.0), corner.center().y);
                    browser
                        .visual(cx)
                        .simulate_mouse_move(held, None, gpui::Modifiers::none());
                    browser.redraw(cx);
                    assert!(
                        with_motion(&browser.window, |motion| motion.leave_at.is_none()),
                        "{case}: back on the buttons the peek holds again"
                    );
                    browser.visual(cx).simulate_event(gpui::MouseExitEvent {
                        position: held,
                        ..Default::default()
                    });
                    browser.redraw(cx);
                    assert!(
                        with_motion(&browser.window, |motion| motion.leave_at.is_some()),
                        "{case}: leaving the window from the buttons starts the peek's way out"
                    );
                    motion_clock::advance(UNPEEK_DELAY);
                    browser.redraw(cx);
                    assert!(
                        !with_motion(&browser.window, |motion| motion.peek),
                        "{case}: and the peek folds away"
                    );
                }
                if tabs == "top" {
                    strip_peek_keeps_the_buttons(&browser, cx, layout, &case);
                }
            }
        }
    }
}

fn strip_peek_keeps_the_buttons(
    browser: &Browser,
    cx: &mut TestAppContext,
    layout: Option<ButtonSides>,
    case: &str,
) {
    use crate::content::auto_hide::{UNPEEK_DELAY, with_motion};
    use crate::sidebar::motion_clock;
    let page = page_rect(browser, cx);
    browser.visual(cx).simulate_mouse_move(
        gpui::point(page.center().x, page.center().y),
        None,
        gpui::Modifiers::none(),
    );
    motion_clock::advance(UNPEEK_DELAY);
    browser.redraw(cx);
    assert!(
        !with_motion(&browser.window, |motion| motion.peek),
        "{case}"
    );
    crate::sidebar::tab_strip::with_peek(&browser.window, |peek| {
        peek.out = true;
        peek.from = 0.0;
        peek.leave_at = None;
        peek.moved_at = Some(motion_clock::now());
    });
    motion_clock::advance(std::time::Duration::from_millis(400));
    browser.redraw(cx);
    let strip = browser.drawn(cx, "strip-peek");
    let listed: Vec<&str> = match layout {
        Some((left, right)) => left
            .iter()
            .chain(right)
            .map(|button| match button {
                gpui::WindowButton::Minimize => "caption-minimize",
                gpui::WindowButton::Maximize => "caption-maximize",
                gpui::WindowButton::Close => "caption-close",
            })
            .collect(),
        None => CAPTIONS.to_vec(),
    };
    for selector in listed.into_iter().chain(["app-menu"]) {
        let drawn = browser
            .bounds(cx, selector)
            .unwrap_or_else(|| panic!("{case}, strip peek: {selector} is reachable"));
        assert!(
            inside(drawn, strip) || !overlap(drawn, page),
            "{case}, strip peek: {selector} {drawn:?} sits on the page outside the strip {strip:?}"
        );
    }
    crate::sidebar::tab_strip::reset_peek(&browser.window);
    browser.redraw(cx);
}

#[gpui::test]
fn hidden_top_strip_peek_starts_the_tabs_after_the_buttons_it_draws(cx: &mut TestAppContext) {
    use crate::sidebar::motion_clock;
    use gpui::WindowButton as B;
    let lead: &[B] = &[B::Close, B::Minimize, B::Maximize];
    let cases: [(Platform, Option<ButtonSides>); 4] = [
        (Platform::Mac, None),
        (Platform::Windows, None),
        (Platform::Linux, None),
        (Platform::Linux, Some((lead, &[]))),
    ];
    for (platform, desktop) in cases {
        let _drawn = super::support::DrawnPlatform::on(cx, platform);
        let _desktop = desktop.map(|(left, right)| DesktopLayout::of(left, right));
        let browser = Browser::open(cx);
        let first = browser.view(cx, |view| view.state.windows[0].tab_ids[0].clone());
        let first_tab: &'static str = Box::leak(format!("strip-tab:{first}").into_boxed_str());
        browser.new_tab(cx, "https://example.com/");
        set(&browser, cx, "tabLayout", "top");
        browser.update(cx, |view, window, cx| {
            view.handle(crate::msg::Msg::command("toggleSidebar"), window, cx);
            view.snap_dock(0.0);
        });
        motion_clock::step_by_hand();
        crate::sidebar::tab_strip::with_peek(&browser.window, |peek| {
            peek.out = true;
            peek.from = 0.0;
            peek.leave_at = None;
            peek.moved_at = Some(motion_clock::now());
        });
        motion_clock::advance(std::time::Duration::from_millis(400));
        browser.redraw(cx);
        let case = format!("{platform:?} {desktop:?}, top strip peek");
        let strip = browser.drawn(cx, "strip-peek");
        let tab = browser.drawn(cx, first_tab);
        let scale = crate::scale::current();
        let points = |x: Pixels| f32::from(x) / scale;
        if platform == Platform::Mac {
            assert!(
                points(tab.left()) >= 86.0,
                "{case}: the tabs clear the native traffic lights {tab:?}"
            );
            motion_clock::run_freely();
            continue;
        }
        let in_strip: Vec<(&str, Bounds<Pixels>)> = [
            "app-menu",
            "caption-minimize",
            "caption-maximize",
            "caption-close",
        ]
        .into_iter()
        .filter_map(|selector| {
            browser
                .bounds(cx, selector)
                .map(|bounds| (selector, bounds))
        })
        .filter(|(_, bounds)| strip.contains(&bounds.center()))
        .collect();
        for (selector, bounds) in &in_strip {
            assert!(
                !overlap(*bounds, tab),
                "{case}: the first tab {tab:?} overlaps {selector} {bounds:?}"
            );
        }
        let drawn: Vec<f32> = in_strip
            .iter()
            .filter(|(_, bounds)| bounds.left() < tab.left())
            .map(|(_, bounds)| points(bounds.right()))
            .collect();
        let drawn_right = drawn.iter().copied().fold(points(strip.left()), f32::max);
        let most = if drawn.is_empty() { 32.0 } else { 16.0 };
        let gap = points(tab.left()) - drawn_right;
        assert!(
            (0.0..=most).contains(&gap),
            "{case}: the first tab {tab:?} starts {gap}pt after the last button it follows, with no empty traffic-light slot"
        );
        motion_clock::run_freely();
    }
}
