use ardia_state::settings::WindowButtons;
use ardia_state::shortcuts::Platform;
use gpui::{
    AnyElement, CursorStyle, Decorations, IntoElement, MouseButton, ParentElement, ResizeEdge,
    Styled, Tiling, Window, WindowDecorations, div, prelude::*, px,
};

use crate::window::caption_buttons::platform;

pub const EDGE: f32 = 5.0;
pub const CORNER: f32 = 10.0;

const TILING_DESKTOPS: [&str; 13] = [
    "hyprland",
    "sway",
    "niri",
    "i3",
    "river",
    "dwl",
    "bspwm",
    "awesome",
    "qtile",
    "xmonad",
    "dwm",
    "herbstluftwm",
    "regolith",
];

fn is_tiling_desktop(current_desktop: &str) -> bool {
    current_desktop.split(':').any(|name| {
        TILING_DESKTOPS
            .iter()
            .any(|known| name.trim().eq_ignore_ascii_case(known))
    })
}

#[cfg(test)]
thread_local! {
    static CURRENT_DESKTOP_FOR_TESTS: std::cell::Cell<&'static str> =
        const { std::cell::Cell::new("") };
}

#[cfg(test)]
pub fn run_on_desktop(current_desktop: &'static str) {
    CURRENT_DESKTOP_FOR_TESTS.with(|cell| cell.set(current_desktop));
}

#[cfg(test)]
pub fn desktop_shapes_windows() -> bool {
    is_tiling_desktop(CURRENT_DESKTOP_FOR_TESTS.with(std::cell::Cell::get))
}

#[cfg(not(test))]
pub fn desktop_shapes_windows() -> bool {
    static SHAPES: std::sync::LazyLock<bool> = std::sync::LazyLock::new(|| {
        std::env::var("XDG_CURRENT_DESKTOP").is_ok_and(|desktop| is_tiling_desktop(&desktop))
    });
    *SHAPES
}

pub fn wanted_decorations(style: WindowButtons) -> WindowDecorations {
    match style {
        WindowButtons::Hidden => WindowDecorations::Server,
        WindowButtons::Native | WindowButtons::TrafficLights => WindowDecorations::Client,
    }
}

thread_local! {
    static SERVER_TITLEBAR: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

fn expects_server_titlebar(style: WindowButtons, backend: &str) -> bool {
    backend == "X11" || wanted_decorations(style) == WindowDecorations::Server
}

pub(crate) fn sync_style(style: WindowButtons, cx: &gpui::App) -> bool {
    let titled = expects_server_titlebar(style, cx.compositor_name());
    let changed = SERVER_TITLEBAR.with(|cell| cell.replace(titled) != titled);
    super::caption_buttons::set_style(style) || changed
}

pub(super) fn server_supplies_titlebar() -> bool {
    SERVER_TITLEBAR.with(std::cell::Cell::get)
}

pub fn follow_decorations(style: WindowButtons, asked: &mut WindowDecorations, window: &Window) {
    let wanted = wanted_decorations(style);
    if wanted != *asked {
        *asked = wanted;
        window.request_decorations(wanted);
    }
}

fn open_edges(window: &Window) -> Option<Tiling> {
    if platform() != Platform::Linux
        || !window.is_resizable()
        || window.is_maximized()
        || window.is_fullscreen()
    {
        return None;
    }
    match window.window_decorations() {
        Decorations::Client { tiling } => Some(tiling),
        Decorations::Server => None,
    }
}

pub fn decorate<T: ParentElement>(root: T, window: &mut Window) -> T {
    let Some(tiling) = open_edges(window) else {
        window.set_client_corner_radii(Default::default());
        return root;
    };
    let side = |edge: ResizeEdge| match edge {
        ResizeEdge::Top => tiling.top,
        ResizeEdge::Bottom => tiling.bottom,
        ResizeEdge::Left => tiling.left,
        ResizeEdge::Right => tiling.right,
        ResizeEdge::TopLeft => tiling.top || tiling.left,
        ResizeEdge::TopRight => tiling.top || tiling.right,
        ResizeEdge::BottomLeft => tiling.bottom || tiling.left,
        ResizeEdge::BottomRight => tiling.bottom || tiling.right,
    };
    let edges = [
        ResizeEdge::Top,
        ResizeEdge::Bottom,
        ResizeEdge::Left,
        ResizeEdge::Right,
        ResizeEdge::TopLeft,
        ResizeEdge::TopRight,
        ResizeEdge::BottomLeft,
        ResizeEdge::BottomRight,
    ]
    .into_iter()
    .filter(|edge| !side(*edge))
    .map(|edge| edge_grip(edge, tiling));
    let radius = |edge| {
        px(if side(edge) || desktop_shapes_windows() {
            0.
        } else {
            super::layout::WINDOW_CORNER_RADIUS
        })
    };
    window.set_client_corner_radii(gpui::Corners {
        top_left: radius(ResizeEdge::TopLeft),
        top_right: radius(ResizeEdge::TopRight),
        bottom_left: radius(ResizeEdge::BottomLeft),
        bottom_right: radius(ResizeEdge::BottomRight),
    });
    root.child(div().absolute().inset_0().children(edges))
}

pub(super) fn slide_page(
    window: &Window,
    layout: &super::layout::ChromeLayout,
    viewport: super::layout::Rect,
    page: AnyElement,
) -> AnyElement {
    let Some(sidebar) = layout.sidebar else {
        return page;
    };
    let Some(area) = window.native_view_area() else {
        return page;
    };
    let (edge, clearance) = if layout.trailing {
        (
            layout.width - viewport.right(),
            window.viewport_size().width - area.right(),
        )
    } else {
        (viewport.x, area.left())
    };
    let shown = layout.sidebar_clip.map_or(sidebar.w, |clip| clip.w);
    let hidden = if sidebar.w > 0.0 {
        (1.0 - shown / sidebar.w).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let inset = (clearance - crate::scale::px(layout.frame.inset)) * hidden;
    let half_pixel = crate::scale::points(px(0.5 / window.scale_factor()));
    if inset <= px(0.) || edge > layout.frame.card_left_at(1.0 - hidden, sidebar.w) + half_pixel {
        return page;
    }
    div()
        .size_full()
        .when(layout.trailing, |this| this.pr(inset))
        .when(!layout.trailing, |this| this.pl(inset))
        .child(page)
        .into_any_element()
}

fn edge_grip(edge: ResizeEdge, tiling: Tiling) -> AnyElement {
    let end = |tiled: bool| px(if tiled { 0.0 } else { CORNER });
    let (selector, cursor) = match edge {
        ResizeEdge::Top => ("resize-edge-top", CursorStyle::ResizeUpDown),
        ResizeEdge::Bottom => ("resize-edge-bottom", CursorStyle::ResizeUpDown),
        ResizeEdge::Left => ("resize-edge-left", CursorStyle::ResizeLeftRight),
        ResizeEdge::Right => ("resize-edge-right", CursorStyle::ResizeLeftRight),
        ResizeEdge::TopLeft => ("resize-edge-top-left", CursorStyle::ResizeUpLeftDownRight),
        ResizeEdge::BottomRight => (
            "resize-edge-bottom-right",
            CursorStyle::ResizeUpLeftDownRight,
        ),
        ResizeEdge::TopRight => ("resize-edge-top-right", CursorStyle::ResizeUpRightDownLeft),
        ResizeEdge::BottomLeft => (
            "resize-edge-bottom-left",
            CursorStyle::ResizeUpRightDownLeft,
        ),
    };
    let grip = div().absolute().debug_selector(move || selector.into());
    let grip = match edge {
        ResizeEdge::Top => grip
            .top_0()
            .left(end(tiling.left))
            .right(end(tiling.right))
            .h(px(EDGE)),
        ResizeEdge::Bottom => grip
            .bottom_0()
            .left(end(tiling.left))
            .right(end(tiling.right))
            .h(px(EDGE)),
        ResizeEdge::Left => grip
            .left_0()
            .top(end(tiling.top))
            .bottom(end(tiling.bottom))
            .w(px(EDGE)),
        ResizeEdge::Right => grip
            .right_0()
            .top(end(tiling.top))
            .bottom(end(tiling.bottom))
            .w(px(EDGE)),
        ResizeEdge::TopLeft => grip.top_0().left_0().size(px(CORNER)),
        ResizeEdge::TopRight => grip.top_0().right_0().size(px(CORNER)),
        ResizeEdge::BottomLeft => grip.bottom_0().left_0().size(px(CORNER)),
        ResizeEdge::BottomRight => grip.bottom_0().right_0().size(px(CORNER)),
    };
    grip.cursor(cursor)
        .on_mouse_down(MouseButton::Left, move |_, window, cx| {
            ardia_telemetry::counts::count("window_resizes_native");
            window.start_window_resize(edge);
            cx.stop_propagation();
        })
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tiling_desktops_are_known_by_any_name_in_the_desktop_list() {
        for desktop in ["Hyprland", "niri", "i3", "sway:wlroots", "Regolith:GNOME"] {
            assert!(is_tiling_desktop(desktop), "{desktop}");
        }
        for desktop in ["", "GNOME", "ubuntu:GNOME", "KDE", "XFCE", "COSMIC"] {
            assert!(!is_tiling_desktop(desktop), "{desktop}");
        }
    }

    #[test]
    fn x11_server_fallback_keeps_its_titlebar_while_wayland_honors_in_app_buttons() {
        for style in [WindowButtons::Native, WindowButtons::TrafficLights] {
            assert!(expects_server_titlebar(style, "X11"));
            assert!(!expects_server_titlebar(style, "Wayland"));
        }
        for backend in ["X11", "Wayland"] {
            assert!(expects_server_titlebar(WindowButtons::Hidden, backend));
        }
    }
}
