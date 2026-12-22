use std::cell::Cell;

use ardia_state::settings::WindowButtons;
use ardia_state::shortcuts::Platform;
use gpui::{
    AnyElement, App, Decorations, Hsla, IntoElement, MouseButton, ParentElement, Rgba, Styled,
    Window, WindowButton, WindowButtonLayout, WindowControlArea, div, linear_color_stop,
    linear_gradient, prelude::*,
};

use crate::look::Palette;
use crate::msg::Msg;
use crate::primitives::controls::{IconButton, keyboard_focus};
use crate::primitives::icons::{Icon, icon};
use crate::primitives::{a11y::Accessible, theme_bridge::hsla};
use crate::scale::px;
use crate::sidebar::header::window_menu;
use crate::window::chrome::Chrome;
use crate::window::place_at::PlaceAt;

pub const BUTTON: f32 = 16.0;
pub const PITCH: f32 = 18.0;
pub const GLYPH: f32 = 10.0;
pub const LEAD: f32 = 7.0;
pub const LIGHT: f32 = 14.0;
pub const LIGHT_PITCH: f32 = 23.0;
pub const LIGHT_RIM: f32 = 0.5;
pub const LIGHT_MARK: f32 = 10.0;
pub const CAPTION_ROW_HEIGHT: f32 = 34.0;
pub const WINDOWS_BUTTON_WIDTH: f32 = 46.0;
pub const WINDOWS_BUTTON_HEIGHT: f32 = 32.0;
pub const WINDOWS_STRIP_WIDTH: f32 = WINDOWS_BUTTON_WIDTH * 3.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Control {
    Menu,
    Minimize,
    Maximize,
    Restore,
    Close,
    CloseLight,
    MinimizeLight,
    ZoomLight,
}

impl Control {
    pub fn area(self) -> Option<WindowControlArea> {
        match self {
            Control::Menu => None,
            Control::Minimize | Control::MinimizeLight => Some(WindowControlArea::Min),
            Control::Maximize | Control::Restore | Control::ZoomLight => {
                Some(WindowControlArea::Max)
            }
            Control::Close | Control::CloseLight => Some(WindowControlArea::Close),
        }
    }

    pub fn is_light(self) -> bool {
        matches!(
            self,
            Control::CloseLight | Control::MinimizeLight | Control::ZoomLight
        )
    }

    fn glyph(self) -> Icon {
        match self {
            Control::Menu => Icon::Ellipsis,
            Control::Minimize | Control::MinimizeLight => Icon::Minus,
            Control::Maximize | Control::ZoomLight => Icon::Square,
            Control::Restore => Icon::Tabs,
            Control::Close | Control::CloseLight => Icon::XMark,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Control::Menu => "Menu",
            Control::Minimize | Control::MinimizeLight => "Minimize",
            Control::Maximize => "Maximize",
            Control::Restore => "Restore Down",
            Control::ZoomLight => "Zoom",
            Control::Close | Control::CloseLight => "Close",
        }
    }

    pub fn selector(self) -> &'static str {
        match self {
            Control::Menu => "app-menu",
            Control::Minimize => "caption-minimize",
            Control::Maximize => "caption-maximize",
            Control::Restore => "caption-restore",
            Control::Close => "caption-close",
            Control::CloseLight => "traffic-light-close",
            Control::MinimizeLight => "traffic-light-minimize",
            Control::ZoomLight => "traffic-light-zoom",
        }
    }
}

thread_local! {
    static STYLE: Cell<WindowButtons> = const { Cell::new(WindowButtons::Native) };
    static DESKTOP_LAYOUT: Cell<Option<WindowButtonLayout>> = const { Cell::new(None) };
}

pub fn style() -> WindowButtons {
    STYLE.with(Cell::get)
}

pub fn set_style(style: WindowButtons) -> bool {
    STYLE.with(|cell| cell.replace(style) != style)
}

pub fn set_desktop_layout(layout: Option<WindowButtonLayout>) -> bool {
    DESKTOP_LAYOUT.with(|cell| cell.replace(layout) != layout)
}

fn desktop_layout() -> Option<WindowButtonLayout> {
    #[cfg(test)]
    if let Some(layout) = DESKTOP_LAYOUT_FOR_TESTS.with(Cell::get) {
        return layout;
    }
    DESKTOP_LAYOUT.with(Cell::get)
}

#[cfg(test)]
thread_local! {
    static DESKTOP_LAYOUT_FOR_TESTS: Cell<Option<Option<WindowButtonLayout>>> =
        const { Cell::new(None) };
}

#[cfg(test)]
pub fn lay_out_as(layout: Option<Option<WindowButtonLayout>>) {
    DESKTOP_LAYOUT_FOR_TESTS.with(|cell| cell.set(layout));
}

pub fn style_choosable(platform: Platform) -> bool {
    platform == Platform::Linux
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Sides {
    pub leading: Vec<Control>,
    pub trailing: Vec<Control>,
}

impl Sides {
    fn all(self) -> Vec<Control> {
        let mut all = self.leading;
        all.extend(self.trailing);
        all
    }
}

fn native_control(button: WindowButton, maximized: bool) -> Control {
    match button {
        WindowButton::Minimize => Control::Minimize,
        WindowButton::Maximize if maximized => Control::Restore,
        WindowButton::Maximize => Control::Maximize,
        WindowButton::Close => Control::Close,
    }
}

fn native_sides(layout: Option<WindowButtonLayout>, maximized: bool) -> Sides {
    let side = |slots: &[Option<WindowButton>]| -> Vec<Control> {
        slots
            .iter()
            .flatten()
            .map(|button| native_control(*button, maximized))
            .collect()
    };
    match layout {
        Some(layout) => Sides {
            leading: side(&layout.left),
            trailing: side(&layout.right),
        },
        None => Sides {
            leading: Vec::new(),
            trailing: side(&[
                Some(WindowButton::Minimize),
                Some(WindowButton::Maximize),
                Some(WindowButton::Close),
            ]),
        },
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WindowFrame {
    pub full_screen: bool,
    pub titled_by_desktop: bool,
}

impl WindowFrame {
    pub const OWN: WindowFrame = WindowFrame::own(false);

    pub const fn own(full_screen: bool) -> WindowFrame {
        WindowFrame {
            full_screen,
            titled_by_desktop: false,
        }
    }

    pub fn of(window: &Window, full_screen: bool) -> WindowFrame {
        WindowFrame {
            full_screen,
            titled_by_desktop: titled_by_desktop(window),
        }
    }

    pub fn with_full_screen(self, full_screen: bool) -> WindowFrame {
        WindowFrame {
            full_screen,
            ..self
        }
    }
}

pub fn titled_by_desktop(window: &Window) -> bool {
    window.window_decorations() == Decorations::Server
        && super::client_frame::server_supplies_titlebar()
}

pub fn sides(platform: Platform, maximized: bool, frame: WindowFrame) -> Sides {
    let (style, layout) = match platform {
        Platform::Windows => (WindowButtons::Native, None),
        Platform::Linux if frame.titled_by_desktop => (WindowButtons::Hidden, None),
        Platform::Linux => (style(), desktop_layout()),
        Platform::Mac => return Sides::default(),
    };
    if frame.full_screen {
        return Sides::default();
    }
    match style {
        WindowButtons::Native => native_sides(layout, maximized),
        WindowButtons::TrafficLights => Sides {
            leading: Vec::new(),
            trailing: vec![
                Control::CloseLight,
                Control::MinimizeLight,
                Control::ZoomLight,
            ],
        },
        WindowButtons::Hidden => Sides::default(),
    }
}

pub fn captions(platform: Platform, maximized: bool, frame: WindowFrame) -> Vec<Control> {
    sides(platform, maximized, frame).all()
}

fn lights(shown: &[Control]) -> bool {
    shown.first().is_some_and(|control| control.is_light())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Spot {
    ArcSidebar,
    DiaSidebar,
    Strip,
    Bare,
    BareToolbar,
}

impl Spot {
    pub fn of(layout: &crate::window::layout::ChromeLayout) -> Spot {
        use ardia_state::model::EffectiveLayout;
        if layout.strip.is_some() {
            Spot::Strip
        } else if layout.controls.is_none() {
            Self::without_tabs(layout)
        } else if layout.layout == EffectiveLayout::ArcSidebar {
            Spot::ArcSidebar
        } else {
            Spot::DiaSidebar
        }
    }

    fn without_tabs(layout: &crate::window::layout::ChromeLayout) -> Spot {
        if layout.layout == ardia_state::model::EffectiveLayout::ArcSidebar {
            Spot::Bare
        } else {
            Spot::BareToolbar
        }
    }

    fn sidebar(self) -> bool {
        matches!(self, Spot::ArcSidebar | Spot::DiaSidebar)
    }

    fn bare(self) -> bool {
        matches!(self, Spot::Bare | Spot::BareToolbar)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Placement {
    pub spot: Vec<Control>,
    pub row_end: Vec<Control>,
    pub corner: Vec<Control>,
    pub header_menu: bool,
    pub caption_row: bool,
}

pub fn placement(platform: Platform, spot: Spot, maximized: bool, frame: WindowFrame) -> Placement {
    let sides = sides(platform, maximized, frame);
    match platform {
        Platform::Mac => Placement::default(),
        Platform::Windows => Placement {
            spot: if spot.bare() {
                Vec::new()
            } else {
                vec![Control::Menu]
            },
            ..Placement::default()
        },
        Platform::Linux if frame.full_screen => Placement {
            spot: if spot.bare() {
                Vec::new()
            } else {
                vec![Control::Menu]
            },
            ..Placement::default()
        },
        Platform::Linux => linux_placement(sides, spot),
    }
}

fn linux_placement(sides: Sides, spot: Spot) -> Placement {
    if sides.leading.is_empty() || lights(&sides.trailing) {
        return trailing_placement(sides.trailing, spot);
    }
    let mut menu_row = vec![Control::Menu];
    menu_row.extend(sides.trailing.iter().copied());
    match spot {
        Spot::ArcSidebar => Placement {
            spot: sides.leading,
            row_end: menu_row,
            caption_row: true,
            ..Placement::default()
        },
        Spot::DiaSidebar | Spot::Strip => Placement {
            spot: sides.leading,
            corner: menu_row,
            ..Placement::default()
        },
        Spot::BareToolbar => Placement {
            corner: sides.leading.into_iter().chain(menu_row).collect(),
            ..Placement::default()
        },
        Spot::Bare => Placement::default(),
    }
}

fn trailing_placement(shown: Vec<Control>, spot: Spot) -> Placement {
    let menu_row = || {
        let mut row = vec![Control::Menu];
        row.extend(shown.iter().copied());
        row
    };
    if lights(&shown) {
        let header = spot.sidebar();
        return Placement {
            spot: if spot.bare() {
                Vec::new()
            } else {
                shown.clone()
            },
            corner: if spot == Spot::Strip {
                vec![Control::Menu]
            } else {
                Vec::new()
            },
            header_menu: header,
            caption_row: spot == Spot::ArcSidebar,
            ..Placement::default()
        };
    }
    if shown.is_empty() {
        return Placement {
            corner: if spot == Spot::Strip {
                vec![Control::Menu]
            } else {
                Vec::new()
            },
            header_menu: spot.sidebar(),
            ..Placement::default()
        };
    }
    match spot {
        Spot::ArcSidebar => Placement {
            spot: menu_row(),
            caption_row: true,
            ..Placement::default()
        },
        Spot::Bare => Placement::default(),
        Spot::DiaSidebar | Spot::Strip | Spot::BareToolbar => Placement {
            corner: menu_row(),
            ..Placement::default()
        },
    }
}

pub fn controls(platform: Platform, maximized: bool, frame: WindowFrame) -> Vec<Control> {
    placement(platform, Spot::ArcSidebar, maximized, frame).spot
}

pub fn corner_controls_in(
    layout: &crate::window::layout::ChromeLayout,
    platform: Platform,
    maximized: bool,
    frame: WindowFrame,
) -> Vec<Control> {
    placement(platform, Spot::of(layout), maximized, frame).corner
}

pub fn header_menu(
    layout: &crate::window::layout::ChromeLayout,
    platform: Platform,
    frame: WindowFrame,
) -> bool {
    placement(platform, Spot::of(layout), false, frame).header_menu
}

pub fn caption_row(platform: Platform, spot: Spot, frame: WindowFrame) -> bool {
    placement(platform, spot, false, frame).caption_row
}

pub fn wants_corner(platform: Platform, spot: Spot, frame: WindowFrame) -> bool {
    if platform == Platform::Linux {
        !placement(platform, spot, false, frame).corner.is_empty()
    } else if platform == Platform::Windows {
        false
    } else {
        spot.bare()
    }
}

pub fn menu_shown(platform: Platform, spot: Spot, frame: WindowFrame) -> bool {
    placement(platform, spot, false, frame)
        .spot
        .contains(&Control::Menu)
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Metrics {
    pub button: f32,
    pub height: f32,
    pub pitch: f32,
    pub lead: f32,
    pub glyph: f32,
    pub radius: f32,
}

pub const CAPTION_METRICS: Metrics = Metrics {
    button: BUTTON,
    height: BUTTON,
    pitch: PITCH,
    lead: LEAD,
    glyph: GLYPH,
    radius: BUTTON / 2.0,
};

pub const LINUX_METRICS: Metrics = Metrics {
    button: 30.0,
    height: 28.0,
    pitch: 33.0,
    lead: -2.0,
    glyph: 13.0,
    radius: 7.0,
};

pub const WINDOWS_GLYPH: f32 = 10.0;

pub const LIGHT_METRICS: Metrics = Metrics {
    button: LIGHT,
    height: LIGHT,
    pitch: LIGHT_PITCH,
    lead: 0.0,
    glyph: LIGHT_MARK,
    radius: LIGHT / 2.0,
};

pub fn metrics_of(platform: Platform, frame: WindowFrame) -> Metrics {
    if lights(&captions(platform, false, frame.with_full_screen(false))) {
        LIGHT_METRICS
    } else {
        caption_metrics_of(platform)
    }
}

pub fn caption_metrics_of(platform: Platform) -> Metrics {
    if platform == Platform::Linux {
        LINUX_METRICS
    } else {
        CAPTION_METRICS
    }
}

pub fn corner_metrics() -> Metrics {
    caption_metrics_of(platform())
}

pub fn spot_metrics(frame: WindowFrame) -> Metrics {
    metrics_of(platform(), frame)
}

pub fn control_center(first_light: [f32; 2], index: usize, frame: WindowFrame) -> [f32; 2] {
    let row = spot_metrics(frame);
    [
        first_light[0] - row.lead + index as f32 * row.pitch,
        first_light[1],
    ]
}

pub fn close_hover_fill() -> Hsla {
    hsla(ardia_theme::tokens::system::WINDOWS_CLOSE_HOVER)
}

pub fn close_pressed_fill() -> Hsla {
    hsla(ardia_theme::tokens::system::WINDOWS_CLOSE_PRESSED)
}

fn placed_sized(selector: &'static str, center: [f32; 2], width: f32, height: f32) -> gpui::Div {
    div()
        .debug_selector(move || selector.into())
        .absolute()
        .left(px(center[0] - width / 2.0))
        .top(px(center[1] - height / 2.0))
}

pub type CloseWith = std::rc::Rc<dyn Fn(&mut Window, &mut App)>;

pub fn removes_the_window() -> CloseWith {
    std::rc::Rc::new(|window, _| window.remove_window())
}

pub fn press_caption(control: Control, close: &CloseWith, window: &mut Window, cx: &mut App) {
    ardia_telemetry::counts::count("caption_buttons_pressed_by_assistive_tech");
    act(control, close, window, cx);
}

fn act(control: Control, close: &CloseWith, window: &mut Window, cx: &mut App) {
    match control {
        Control::Minimize | Control::MinimizeLight => window.minimize_window(),
        Control::Maximize | Control::Restore | Control::ZoomLight => window.zoom_window(),
        Control::Close | Control::CloseLight => close(window, cx),
        Control::Menu => {}
    }
}

fn clicked_by_the_app(platform: Platform) -> bool {
    platform != Platform::Windows
}

fn takes_clicks(
    this: gpui::Stateful<gpui::Div>,
    control: Control,
    close_with: CloseWith,
) -> gpui::Stateful<gpui::Div> {
    if !clicked_by_the_app(platform()) {
        return this;
    }
    this.on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_click(move |_, window, cx| {
            ardia_telemetry::counts::count("window_buttons_pressed");
            act(control, &close_with, window, cx);
        })
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CaptionInk {
    pub icon: Hsla,
    pub hover: Hsla,
    pub pressed: Hsla,
}

impl CaptionInk {
    pub fn of_palette(p: &Palette) -> CaptionInk {
        CaptionInk {
            icon: p.icon,
            hover: p.toolbar_hover,
            pressed: p.toolbar_pressed,
        }
    }

    pub fn of_toolbar(ink: &crate::content::toolbar::ToolbarInk) -> CaptionInk {
        CaptionInk {
            icon: ink.icon,
            hover: ink.hover,
            pressed: ink.pressed,
        }
    }
}

pub fn corner_caption_ink(
    toolbar: &crate::content::toolbar::ToolbarInk,
    on_plate: bool,
    p: &Palette,
) -> CaptionInk {
    if on_plate {
        CaptionInk::of_palette(p)
    } else {
        CaptionInk::of_toolbar(toolbar)
    }
}

pub fn caption_button(
    control: Control,
    center: [f32; 2],
    p: &Palette,
    close_with: CloseWith,
) -> AnyElement {
    if control.is_light() {
        return traffic_light(control, center, p.dark, close_with);
    }
    inked_caption_button(
        control,
        center,
        CaptionInk::of_palette(p),
        caption_metrics_of(platform()),
        close_with,
    )
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LightArt {
    pub top: Rgba,
    pub bottom: Rgba,
    pub rim: Rgba,
}

const fn srgb(r: f32, g: f32, b: f32) -> Rgba {
    Rgba { r, g, b, a: 1.0 }
}

pub fn light_art(control: Control, dark: bool) -> LightArt {
    match (control, dark) {
        (Control::CloseLight, false) => LightArt {
            top: srgb(0.9216, 0.4627, 0.4118),
            bottom: srgb(0.8824, 0.5098, 0.4784),
            rim: srgb(0.8235, 0.3569, 0.3176),
        },
        (Control::MinimizeLight, false) => LightArt {
            top: srgb(0.9412, 0.7294, 0.3020),
            bottom: srgb(0.9412, 0.7922, 0.3569),
            rim: srgb(0.8000, 0.5882, 0.2235),
        },
        (_, false) => LightArt {
            top: srgb(0.4902, 0.7961, 0.2863),
            bottom: srgb(0.6118, 0.7882, 0.4588),
            rim: srgb(0.4000, 0.6314, 0.2588),
        },
        (Control::CloseLight, true) => LightArt {
            top: srgb(0.9059, 0.4353, 0.3843),
            bottom: srgb(0.9961, 0.6275, 0.5882),
            rim: srgb(0.8863, 0.3882, 0.3333),
        },
        (Control::MinimizeLight, true) => LightArt {
            top: srgb(0.9412, 0.7216, 0.2157),
            bottom: srgb(1.0, 0.9569, 0.4471),
            rim: srgb(0.9529, 0.7451, 0.0196),
        },
        (_, true) => LightArt {
            top: srgb(0.4314, 0.7608, 0.2667),
            bottom: srgb(0.5961, 0.9216, 0.4706),
            rim: srgb(0.3490, 0.7333, 0.0510),
        },
    }
}

const CLOSE_MARK: &str = "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 10 10\" fill=\"none\" stroke=\"#000\" stroke-width=\"1.35\" stroke-linecap=\"round\"><path d=\"M2.5 2.5l5 5M7.5 2.5l-5 5\"/></svg>";
const MINIMIZE_MARK: &str = "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 10 10\" fill=\"none\" stroke=\"#000\" stroke-width=\"1.35\" stroke-linecap=\"round\"><path d=\"M2 5h6\"/></svg>";
const ZOOM_MARK: &str = "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 10 10\" fill=\"none\" stroke=\"#000\" stroke-width=\"1.35\" stroke-linecap=\"round\"><path d=\"M2 5h6M5 2v6\"/></svg>";
const WINDOWS_MINIMIZE_MARK: &str = "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 10 10\" fill=\"none\" stroke=\"#000\" stroke-width=\"1\"><path d=\"M0 5h10\"/></svg>";
const WINDOWS_MAXIMIZE_MARK: &str = "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 10 10\" fill=\"none\" stroke=\"#000\" stroke-width=\"1\"><path d=\"M0.5 0.5h9v9h-9z\"/></svg>";
const WINDOWS_RESTORE_MARK: &str = "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 10 10\" fill=\"none\" stroke=\"#000\" stroke-width=\"1\"><path d=\"M3.5 3.5v-3h6v6h-3M0.5 3.5h6v6h-6z\"/></svg>";
const WINDOWS_CLOSE_MARK: &str = "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 10 10\" fill=\"none\" stroke=\"#000\" stroke-width=\"1\"><path d=\"M0.5 0.5l9 9M9.5 0.5l-9 9\"/></svg>";

fn windows_mark(control: Control) -> Option<&'static str> {
    match control {
        Control::Minimize | Control::MinimizeLight => Some(WINDOWS_MINIMIZE_MARK),
        Control::Maximize | Control::ZoomLight => Some(WINDOWS_MAXIMIZE_MARK),
        Control::Restore => Some(WINDOWS_RESTORE_MARK),
        Control::Close | Control::CloseLight => Some(WINDOWS_CLOSE_MARK),
        Control::Menu => None,
    }
}

fn windows_glyph(control: Control, color: Hsla) -> AnyElement {
    let Some(mark) = windows_mark(control) else {
        return div().into_any_element();
    };
    gpui::svg()
        .debug_selector(move || format!("{}-mark", control.selector()))
        .data(mark.as_bytes())
        .flex_none()
        .size(px(WINDOWS_GLYPH))
        .text_color(color)
        .into_any_element()
}

fn windows_caption_button(
    control: Control,
    ink: CaptionInk,
    close_with: CloseWith,
    top_right_radius: f32,
) -> AnyElement {
    let selector = control.selector();
    let close = control == Control::Close;
    let (hover, pressed) = if close {
        (close_hover_fill(), close_pressed_fill())
    } else {
        (ink.hover, ink.pressed)
    };
    let pressed_with = std::rc::Rc::clone(&close_with);
    let button = div()
        .id(selector)
        .debug_selector(move || selector.into())
        .group(selector)
        .a11y_button(control.label())
        .on_a11y_action(gpui::accesskit::Action::Click, move |_, window, cx| {
            press_caption(control, &pressed_with, window, cx)
        })
        .w(px(WINDOWS_BUTTON_WIDTH))
        .h(px(WINDOWS_BUTTON_HEIGHT))
        .flex_1()
        .min_w_0()
        .flex()
        .items_center()
        .justify_center()
        .when(close && top_right_radius > 0.0, |this| {
            this.rounded_tr(px(top_right_radius))
        })
        .occlude()
        .hover(move |style| style.bg(hover))
        .active(move |style| style.bg(pressed));
    let button = match control.area() {
        Some(area) => button.window_control_area(area),
        None => button,
    };
    if close {
        button
            .child(
                div()
                    .id("windows-caption-close-glyph")
                    .group_hover(selector, |style| style.opacity(0.0))
                    .group_active(selector, |style| style.opacity(0.0))
                    .child(windows_glyph(control, ink.icon)),
            )
            .child(
                div()
                    .id("windows-caption-close-glyph-lit")
                    .absolute()
                    .inset_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .opacity(0.0)
                    .group_hover(selector, |style| style.opacity(1.0))
                    .group_active(selector, |style| style.opacity(1.0))
                    .child(windows_glyph(control, gpui::white())),
            )
            .into_any_element()
    } else {
        button
            .child(windows_glyph(control, ink.icon))
            .into_any_element()
    }
}

pub fn windows_caption_strip(
    maximized: bool,
    frame: WindowFrame,
    ink: CaptionInk,
    close_with: CloseWith,
    top_right_radius: f32,
) -> Option<AnyElement> {
    let shown = captions(Platform::Windows, maximized, frame);
    if shown.is_empty() {
        return None;
    }
    Some(
        div()
            .debug_selector(|| "windows-caption-strip".into())
            .w(px(WINDOWS_STRIP_WIDTH))
            .h(px(WINDOWS_BUTTON_HEIGHT))
            .flex()
            .flex_row()
            .items_center()
            .flex_none()
            .children(shown.into_iter().map(|control| {
                windows_caption_button(
                    control,
                    ink,
                    std::rc::Rc::clone(&close_with),
                    top_right_radius,
                )
            }))
            .into_any_element(),
    )
}

pub fn windows_caption_reveal(
    layout: &crate::window::layout::ChromeLayout,
    maximized: bool,
    frame: WindowFrame,
    ink: CaptionInk,
    close_with: CloseWith,
) -> Option<AnyElement> {
    let strip_rect = layout.caption_reveal_strip()?;
    if strip_rect.w <= 0.0 || strip_rect.h <= 0.0 {
        return None;
    }
    let corner = if maximized {
        0.0
    } else {
        layout.window_edge_radius
    };
    let strip = windows_caption_strip(maximized, frame, ink, close_with, corner)?;
    let right_inset = (layout.width - (strip_rect.x + strip_rect.w)).max(0.0);
    Some(
        div()
            .debug_selector(|| "windows-caption-reveal".into())
            .absolute()
            .left(px(strip_rect.x))
            .right(px(right_inset))
            .top(px(strip_rect.y))
            .h(px(strip_rect.h))
            .overflow_hidden()
            .child(
                div()
                    .absolute()
                    .right(px(0.0))
                    .top(px(0.0))
                    .w(px(WINDOWS_STRIP_WIDTH))
                    .h(px(WINDOWS_BUTTON_HEIGHT))
                    .child(strip),
            )
            .into_any_element(),
    )
}

pub fn windows_caption_toolbar(
    layout: &crate::window::layout::ChromeLayout,
    maximized: bool,
    frame: WindowFrame,
    ink: CaptionInk,
    plate: Hsla,
    close_with: CloseWith,
) -> Option<AnyElement> {
    let rect = layout.windows_strip?;
    let radius = layout.frame.radius;
    let strip = windows_caption_strip(maximized, frame, ink, close_with, radius)?;
    let page = layout.page();
    let covers_page = page.w > 0.0
        && page.h > 0.0
        && page.y < rect.y + rect.h
        && page.x < rect.x + rect.w
        && rect.x < page.x + page.w;
    Some(
        div()
            .debug_selector(|| "windows-caption-toolbar".into())
            .absolute()
            .left(px(rect.x))
            .top(px(rect.y))
            .w(px(rect.w))
            .h(px(rect.h))
            .when(covers_page, |this| {
                this.bg(plate)
                    .rounded_tr(px(radius))
                    .child(crate::content::web_slot::page_hole(0.0))
            })
            .child(strip)
            .into_any_element(),
    )
}

pub fn pointer_in_windows_strip(
    rect: Option<crate::window::layout::Rect>,
    position: gpui::Point<gpui::Pixels>,
    _window: &Window,
) -> bool {
    if platform() != Platform::Windows {
        return false;
    }
    let (x, y) = crate::scale::logical_point(position);
    rect.is_some_and(|rect| rect.contains(x, y))
}

pub fn pointer_over_windows_controls(position: gpui::Point<gpui::Pixels>, window: &Window) -> bool {
    if platform() != Platform::Windows {
        return false;
    }
    let scale = crate::scale::current();
    let viewport = window.viewport_size();
    let right_gap = f32::from(viewport.width) - f32::from(position.x);
    right_gap >= 0.0 && right_gap <= WINDOWS_STRIP_WIDTH * scale
}

pub fn traffic_light(
    control: Control,
    center: [f32; 2],
    dark: bool,
    close_with: CloseWith,
) -> AnyElement {
    let selector = control.selector();
    let art = light_art(control, dark);
    let pressed_with = std::rc::Rc::clone(&close_with);
    let mark = match control {
        Control::CloseLight => CLOSE_MARK,
        Control::MinimizeLight => MINIMIZE_MARK,
        _ => ZOOM_MARK,
    };
    let light = placed_sized(selector, center, LIGHT, LIGHT)
        .id(selector)
        .group(selector)
        .a11y_button(control.label())
        .on_a11y_action(gpui::accesskit::Action::Click, move |_, window, cx| {
            press_caption(control, &pressed_with, window, cx)
        })
        .size(px(LIGHT))
        .rounded(px(LIGHT / 2.0))
        .border(px(LIGHT_RIM))
        .border_color(art.rim)
        .bg(linear_gradient(
            180.0,
            linear_color_stop(art.top, 0.0),
            linear_color_stop(art.bottom, 1.0),
        ))
        .flex()
        .items_center()
        .justify_center()
        .occlude();
    takes_clicks(light, control, close_with)
        .child(
            gpui::svg()
                .debug_selector(move || format!("{selector}-mark"))
                .data(mark.as_bytes())
                .flex_none()
                .size(px(LIGHT_MARK))
                .text_color(hsla(ardia_theme::tokens::caption_glyph()))
                .opacity(0.0)
                .group_hover(selector, |style| style.opacity(1.0)),
        )
        .into_any_element()
}

pub fn inked_caption_button(
    control: Control,
    center: [f32; 2],
    ink: CaptionInk,
    m: Metrics,
    close_with: CloseWith,
) -> AnyElement {
    let selector = control.selector();
    let close = control == Control::Close;
    let (hover, pressed) = if close {
        (close_hover_fill(), close_pressed_fill())
    } else {
        (ink.hover, ink.pressed)
    };
    let glyph = |color: Hsla| icon(control.glyph(), m.glyph, color);
    let pressed_with = std::rc::Rc::clone(&close_with);
    let button = IconButton::toolbar_surface_on(
        placed_sized(selector, center, m.button, m.height),
        selector,
        control.label(),
        m.button,
        m.radius,
        false,
        (hover, pressed),
    )
    .absolute()
    .h(px(m.height))
    .group(selector)
    .on_a11y_action(gpui::accesskit::Action::Click, move |_, window, cx| {
        press_caption(control, &pressed_with, window, cx)
    })
    .occlude();
    let button = match control.area() {
        Some(area) => button.window_control_area(area),
        None => button,
    };
    let button = takes_clicks(button, control, close_with);
    if close {
        button
            .child(
                div()
                    .id("caption-close-glyph")
                    .group_hover(selector, |style| style.opacity(0.0))
                    .group_active(selector, |style| style.opacity(0.0))
                    .child(glyph(ink.icon)),
            )
            .child(
                div()
                    .id("caption-close-glyph-lit")
                    .centred_overlay()
                    .opacity(0.0)
                    .group_hover(selector, |style| style.opacity(1.0))
                    .group_active(selector, |style| style.opacity(1.0))
                    .child(glyph(hsla(ardia_theme::RgbaColor::WHITE))),
            )
            .into_any_element()
    } else {
        button.child(glyph(ink.icon)).into_any_element()
    }
}

pub fn caption_buttons(
    first_light: [f32; 2],
    p: &Palette,
    platform: Platform,
    maximized: bool,
    frame: WindowFrame,
    close: CloseWith,
) -> Vec<AnyElement> {
    let shown = captions(platform, maximized, frame);
    let m = utility_metrics(&shown, platform);
    shown
        .into_iter()
        .enumerate()
        .map(|(index, control)| {
            let center = [
                first_light[0] - m.lead + index as f32 * m.pitch,
                first_light[1],
            ];
            let close = std::rc::Rc::clone(&close);
            if control.is_light() {
                traffic_light(control, center, p.dark, close)
            } else {
                inked_caption_button(control, center, CaptionInk::of_palette(p), m, close)
            }
        })
        .collect()
}

pub(crate) fn closes_the_browser_window(c: &Chrome) -> CloseWith {
    let emit = c.emit.clone();
    std::rc::Rc::new(move |window, cx| {
        emit.send(
            Msg::command(ardia_state::commands::Command::CloseWindow.id()),
            window,
            cx,
        )
    })
}

pub const CORNER_INSET: f32 = ardia_theme::tokens::space::M;
pub const CORNER_GAP: f32 = ardia_theme::tokens::space::XS;
pub const CORNER_PLATE_PAD: f32 = 3.0;

pub fn corner_first(corner: [f32; 2], count: usize) -> [f32; 2] {
    let m = corner_metrics();
    let last = corner[0] - CORNER_INSET - m.button / 2.0;
    [last - count.saturating_sub(1) as f32 * m.pitch, corner[1]]
}

pub fn corner_room(count: usize) -> f32 {
    let m = corner_metrics();
    if count == 0 {
        0.0
    } else {
        CORNER_INSET + m.button + (count - 1) as f32 * m.pitch + CORNER_GAP
    }
}

pub fn toolbar_corner_room(
    layout: &crate::window::layout::ChromeLayout,
    platform: Platform,
    pane_right: f32,
) -> f32 {
    if platform == Platform::Windows {
        return if layout.windows_strip.is_some() && pane_right >= layout.card.w - 0.5 {
            WINDOWS_STRIP_WIDTH
        } else {
            0.0
        };
    }
    if platform == Platform::Mac
        || layout.window_frame.full_screen
        || layout.page_full_screen
        || pane_right < layout.card.w - 0.5
    {
        return 0.0;
    }
    let room = |spot| {
        corner_room(
            placement(platform, spot, false, layout.window_frame)
                .corner
                .len(),
        )
    };
    let spot = Spot::of(layout);
    let current = if layout.caption_corner.is_some() && !corner_in_strip(layout) {
        room(spot)
    } else {
        0.0
    };
    if spot.bare() {
        return current;
    }
    let hidden = layout.toolbar_corner_share();
    if hidden <= 0.0 {
        return current;
    }
    let bare = room(Spot::without_tabs(layout));
    current + (bare - current).max(0.0) * hidden
}

pub fn corner_in_strip(layout: &crate::window::layout::ChromeLayout) -> bool {
    layout
        .caption_corner
        .is_some_and(|corner| layout.strip.is_some() && corner[1] < layout.card.y)
}

pub fn strip_corner_room(layout: &crate::window::layout::ChromeLayout, platform: Platform) -> f32 {
    if corner_in_strip(layout) {
        corner_room(
            corner_controls_in(
                layout,
                platform,
                false,
                layout.window_frame.with_full_screen(false),
            )
            .len(),
        )
    } else {
        0.0
    }
}

pub fn strip_slot_empty(platform: Platform, frame: WindowFrame) -> bool {
    placement(platform, Spot::Strip, false, frame)
        .spot
        .is_empty()
}

pub fn bar_trailing_edge(
    layout: &crate::window::layout::ChromeLayout,
    platform: Platform,
    bar_width: f32,
    edge: f32,
) -> f32 {
    edge + toolbar_corner_room(layout, platform, bar_width)
}

pub const MOST_CONTROLS: usize = 4;

pub fn controls_on_screen(
    first_light: [f32; 2],
    window_width: f32,
    sidebar_width: f32,
    spot: Spot,
    frame: WindowFrame,
) -> bool {
    let platform = platform();
    let (count, row_end) = if platform == Platform::Linux || platform == Platform::Windows {
        let placed = placement(platform, spot, false, frame);
        (placed.spot.len(), placed.row_end.len())
    } else {
        (MOST_CONTROLS, 0)
    };
    let inside = |first: [f32; 2], last: [f32; 2], m: Metrics| {
        first[0] - m.button / 2.0 >= 0.0 && last[0] + m.button / 2.0 <= window_width
    };
    let spot_inside = count == 0 || {
        let m = if count == 1 && platform == Platform::Linux {
            caption_metrics_of(platform)
        } else {
            spot_metrics(frame)
        };
        inside(
            control_center(first_light, 0, frame),
            control_center(first_light, count - 1, frame),
            m,
        )
    };
    let row_end_inside = row_end == 0 || {
        let m = caption_metrics_of(platform);
        let first = row_end_first(first_light, sidebar_width, row_end);
        inside(
            first,
            [first[0] + (row_end - 1) as f32 * m.pitch, first[1]],
            m,
        )
    };
    spot_inside && row_end_inside
}

pub fn row_end_first(first_light: [f32; 2], sidebar_width: f32, count: usize) -> [f32; 2] {
    let m = caption_metrics_of(platform());
    let sidebar_left = first_light[0] - ardia_theme::layout::lights::ARC_CENTER[0];
    let last = sidebar_left + sidebar_width - crate::sidebar::header::TOOLS_EDGE - m.button / 2.0;
    [
        last - count.saturating_sub(1) as f32 * m.pitch,
        first_light[1],
    ]
}

pub fn leading_overhang(platform: Platform, spot: Spot, frame: WindowFrame) -> f32 {
    if platform != Platform::Linux {
        return 0.0;
    }
    let placed = placement(platform, spot, false, frame);
    let count = placed.spot.len();
    if count == 0 || placed.caption_row || lights(&placed.spot) {
        return 0.0;
    }
    let m = metrics_of(platform, frame);
    let row_right = -m.lead + (count - 1) as f32 * m.pitch + m.button / 2.0;
    let lights_right = (CAPTION_COUNT - 1) as f32 * LIGHT_PITCH + LIGHT / 2.0;
    (row_right - lights_right).max(0.0)
}

fn utility_metrics(shown: &[Control], platform: Platform) -> Metrics {
    if lights(shown) {
        LIGHT_METRICS
    } else {
        caption_metrics_of(platform)
    }
}

pub fn utility_row_right(first_light: [f32; 2], platform: Platform, frame: WindowFrame) -> f32 {
    let shown = captions(platform, false, frame);
    if shown.is_empty() {
        return 0.0;
    }
    let m = utility_metrics(&shown, platform);
    first_light[0] - m.lead + (shown.len() - 1) as f32 * m.pitch + m.button / 2.0
}

#[cfg(test)]
thread_local! {
    static PLATFORM_FOR_TESTS: std::cell::Cell<Option<Platform>> =
        const { std::cell::Cell::new(None) };
}

#[cfg(test)]
pub fn draw_as(platform: Option<Platform>) {
    PLATFORM_FOR_TESTS.with(|cell| cell.set(platform));
}

pub fn platform() -> Platform {
    #[cfg(test)]
    if let Some(platform) = PLATFORM_FOR_TESTS.with(std::cell::Cell::get) {
        return platform;
    }
    Platform::current()
}

pub fn corner_left(
    layout: &crate::window::layout::ChromeLayout,
    platform: Platform,
) -> Option<f32> {
    let corner = layout.caption_corner?;
    let count = corner_controls_in(
        layout,
        platform,
        false,
        layout.window_frame.with_full_screen(false),
    )
    .len();
    (count > 0).then(|| corner_first(corner, count)[0] - corner_metrics().button / 2.0)
}

pub const CAPTION_COUNT: usize = 3;

pub fn corner_floor() -> f32 {
    let m = corner_metrics();
    let most = if platform() == Platform::Linux {
        CAPTION_COUNT + 1
    } else {
        CAPTION_COUNT
    };
    CORNER_INSET + m.button + (most - 1) as f32 * m.pitch
}

pub fn corner_plate(
    layout: &crate::window::layout::ChromeLayout,
    count: usize,
) -> Option<crate::window::layout::Rect> {
    let corner = layout.caption_corner?;
    if count == 0 || platform() == Platform::Linux {
        return None;
    }
    let first = corner_first(corner, count);
    let m = corner_metrics();
    let top = corner[1] - m.height / 2.0 - CORNER_PLATE_PAD;
    let bottom = corner[1] + m.height / 2.0 + CORNER_PLATE_PAD;
    if layout.card.y + layout.toolbar >= bottom {
        return None;
    }
    let left = first[0] - m.button / 2.0 - CORNER_PLATE_PAD;
    let right = corner[0] - CORNER_INSET + CORNER_PLATE_PAD;
    Some(crate::window::layout::Rect::new(
        left,
        top,
        right - left,
        bottom - top,
    ))
}

pub fn page_corner_plate(
    layout: &crate::window::layout::ChromeLayout,
) -> Option<crate::window::layout::Rect> {
    corner_plate(
        layout,
        corner_controls_in(
            layout,
            platform(),
            false,
            layout.window_frame.with_full_screen(false),
        )
        .len(),
    )
}

pub fn top_below_corner_plate(
    plate: Option<crate::window::layout::Rect>,
    left: f32,
    width: f32,
    top: f32,
) -> f32 {
    plate
        .filter(|plate| left < plate.right() && left + width > plate.x)
        .map_or(top, |plate| top.max(plate.bottom()))
}

pub fn page_top_clear_of_corner(
    layout: &crate::window::layout::ChromeLayout,
    left: f32,
    width: f32,
    top: f32,
) -> f32 {
    top_below_corner_plate(page_corner_plate(layout), left, width, top)
}

pub fn corner_captions(
    c: &Chrome,
    platform: Platform,
    maximized: bool,
    frame: WindowFrame,
    window: &mut Window,
    cx: &mut App,
) -> Vec<AnyElement> {
    let Some(corner) = c.layout.caption_corner else {
        return Vec::new();
    };
    let (corner, fade) = if platform == Platform::Linux {
        match crate::window::caption_fit::linux_corner_on_its_bar(c, corner) {
            Some(on_bar) => on_bar,
            None => return Vec::new(),
        }
    } else {
        (corner, 1.0)
    };
    let shown = corner_controls_in(c.layout, platform, maximized, frame);
    let first = corner_first(corner, shown.len());
    let plate = corner_plate(c.layout, shown.len()).map(|rect| {
        let radius = rect.h / 2.0;
        div()
            .debug_selector(|| "caption-corner-plate".into())
            .place_at(rect)
            .rounded(px(radius))
            .bg(c.p.card)
            .occlude()
            .window_control_area(WindowControlArea::Drag)
            .child(crate::content::web_slot::page_hole(radius))
            .into_any_element()
    });
    if shown.is_empty() {
        return Vec::new();
    }
    let ink = corner_caption_ink(
        &crate::content::toolbar::corner_ink(c),
        plate.is_some(),
        c.p,
    );
    let m = corner_metrics();
    let left = first[0] - m.button / 2.0;
    let top = first[1] - m.height / 2.0;
    let menu_look = MenuLook {
        icon: if shown.len() == 1 {
            Icon::LineThree
        } else {
            Icon::Ellipsis
        },
        ..MenuLook::of(m)
    };
    let group = div()
        .debug_selector(|| "caption-corner".into())
        .absolute()
        .left(px(left))
        .top(px(top))
        .w(px(corner[0] - CORNER_INSET - left))
        .h(px(m.height))
        .when(fade < 1.0, |group| group.opacity(fade))
        .children(shown.into_iter().enumerate().map(|(index, control)| {
            let center = [m.button / 2.0 + index as f32 * m.pitch, m.height / 2.0];
            if control == Control::Menu {
                menu_element(c.emit, c.p, menu_look, center, [left, top], window, cx)
                    .into_any_element()
            } else {
                inked_caption_button(control, center, ink, m, closes_the_browser_window(c))
            }
        }))
        .into_any_element();
    plate.into_iter().chain([group]).collect()
}

pub fn menu_anchor(center: [f32; 2], origin: [f32; 2]) -> gpui::Point<gpui::Pixels> {
    sized_menu_anchor(center, origin, BUTTON, BUTTON)
}

fn sized_menu_anchor(
    center: [f32; 2],
    origin: [f32; 2],
    width: f32,
    height: f32,
) -> gpui::Point<gpui::Pixels> {
    gpui::point(
        px(center[0] + origin[0] - width / 2.0),
        px(center[1] + origin[1] + height / 2.0),
    )
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MenuLook {
    pub icon: Icon,
    pub size: f32,
    pub height: f32,
    pub radius: f32,
    pub glyph: f32,
}

impl MenuLook {
    pub fn of(m: Metrics) -> MenuLook {
        MenuLook {
            icon: Icon::Ellipsis,
            size: m.button,
            height: m.height,
            radius: m.radius,
            glyph: m.glyph,
        }
    }
}

fn menu_control(
    c: &Chrome,
    m: Metrics,
    center: [f32; 2],
    origin: [f32; 2],
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let titlebar = c.layout.sidebar.is_some() && c.layout.peek.is_none();
    menu_element(c.emit, c.p, MenuLook::of(m), center, origin, window, cx)
        .when(titlebar, window_menu::guard)
        .into_any_element()
}

fn menu_element(
    emit: &crate::msg::Emit,
    p: &Palette,
    look: MenuLook,
    center: [f32; 2],
    origin: [f32; 2],
    window: &mut Window,
    cx: &mut App,
) -> gpui::Stateful<gpui::Div> {
    let id: gpui::ElementId = "app-menu-key".into();
    let focus = keyboard_focus(&id, true, window, cx);
    let laid_out = sized_menu_anchor(center, origin, look.size, look.height);
    let drawn: std::rc::Rc<Cell<Option<gpui::Bounds<gpui::Pixels>>>> = std::rc::Rc::default();
    let measured = std::rc::Rc::clone(&drawn);
    placed_sized(Control::Menu.selector(), center, look.size, look.height)
        .id(id)
        .child(
            gpui::canvas(
                move |bounds, _, _| measured.set(Some(bounds)),
                |_, _, _, _| {},
            )
            .absolute()
            .inset_0(),
        )
        .flex()
        .items_center()
        .justify_center()
        .child(
            crate::sidebar::app_menu::button(
                emit,
                p,
                look.icon,
                look.size.min(look.height),
                look.radius,
                look.glyph,
                move || drawn.get().map_or(laid_out, |b| b.bottom_left()),
            )
            .keyboard(focus, p),
        )
}

#[derive(IntoElement)]
pub struct HeaderMenu {
    pub docked: bool,
    pub emit: crate::msg::Emit,
    pub p: Palette,
    pub look: MenuLook,
    pub center: [f32; 2],
    pub origin: [f32; 2],
}

impl RenderOnce for HeaderMenu {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        menu_element(
            &self.emit,
            &self.p,
            self.look,
            self.center,
            self.origin,
            window,
            cx,
        )
        .when(self.docked, window_menu::guard)
    }
}

pub fn window_controls(
    c: &Chrome,
    platform: Platform,
    maximized: bool,
    frame: WindowFrame,
    origin: [f32; 2],
    window: &mut Window,
    cx: &mut App,
) -> Vec<AnyElement> {
    let Some(first) = c.layout.controls else {
        return Vec::new();
    };
    let first = [first[0] - origin[0], first[1] - origin[1]];
    window_controls_at(c, first, platform, maximized, frame, origin, window, cx)
}

#[allow(clippy::too_many_arguments)]
pub fn window_controls_at(
    c: &Chrome,
    first: [f32; 2],
    platform: Platform,
    maximized: bool,
    frame: WindowFrame,
    origin: [f32; 2],
    window: &mut Window,
    cx: &mut App,
) -> Vec<AnyElement> {
    if platform == Platform::Windows && c.layout.sidebar_shows_address() {
        return Vec::new();
    }
    let placed = placement(platform, Spot::of(c.layout), maximized, frame);
    let row_end = row_end_controls(c, first, placed.row_end, origin, window, cx);
    draw_controls(c, first, placed.spot, frame, origin, window, cx)
        .into_iter()
        .chain(row_end)
        .collect()
}

fn row_end_controls(
    c: &Chrome,
    first_light: [f32; 2],
    shown: Vec<Control>,
    origin: [f32; 2],
    window: &mut Window,
    cx: &mut App,
) -> Vec<AnyElement> {
    let m = caption_metrics_of(platform());
    let first = row_end_first(first_light, c.layout.sidebar_width, shown.len());
    shown
        .into_iter()
        .enumerate()
        .map(|(index, control)| {
            let center = [first[0] + index as f32 * m.pitch, first[1]];
            if control == Control::Menu {
                menu_control(c, m, center, origin, window, cx)
            } else {
                caption_button(control, center, c.p, closes_the_browser_window(c))
            }
        })
        .collect()
}

pub fn strip_peek_controls(
    platform: Platform,
    maximized: bool,
    frame: WindowFrame,
    corner_holds_captions: bool,
) -> Vec<Control> {
    let cornered = if corner_holds_captions {
        placement(platform, Spot::BareToolbar, maximized, frame).corner
    } else {
        Vec::new()
    };
    let strip = placement(platform, Spot::Strip, maximized, frame);
    let mut out: Vec<Control> = strip
        .spot
        .into_iter()
        .filter(|control| !cornered.contains(control) || *control == Control::Menu)
        .collect();
    for control in strip.corner {
        if !cornered.contains(&control) && !out.contains(&control) {
            out.push(control);
        }
    }
    out
}

#[allow(clippy::too_many_arguments)]
pub fn strip_peek_window_controls(
    c: &Chrome,
    first: [f32; 2],
    platform: Platform,
    maximized: bool,
    frame: WindowFrame,
    origin: [f32; 2],
    window: &mut Window,
    cx: &mut App,
) -> Vec<AnyElement> {
    draw_controls(
        c,
        first,
        strip_peek_controls(
            platform,
            maximized,
            frame,
            crate::window::caption_fit::corner_holds_captions(c, platform),
        ),
        frame,
        origin,
        window,
        cx,
    )
}

pub fn strip_body_right(
    layout: &crate::window::layout::ChromeLayout,
    platform: Platform,
    body_right: f32,
    pad: f32,
) -> f32 {
    corner_left(layout, platform).map_or(pad, |left| pad.max(body_right - left + CORNER_GAP))
}

fn draw_controls(
    c: &Chrome,
    first: [f32; 2],
    shown: Vec<Control>,
    frame: WindowFrame,
    origin: [f32; 2],
    window: &mut Window,
    cx: &mut App,
) -> Vec<AnyElement> {
    shown
        .into_iter()
        .enumerate()
        .map(|(index, control)| {
            let center = control_center(first, index, frame);
            if control == Control::Menu {
                let m = caption_metrics_of(platform());
                menu_control(c, m, center, origin, window, cx)
            } else {
                caption_button(control, center, c.p, closes_the_browser_window(c))
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use ardia_theme::layout::lights;

    struct Pinned(WindowButtons);

    impl Pinned {
        fn on(platform: Platform) -> Pinned {
            draw_as(Some(platform));
            Pinned(style())
        }
    }

    impl Drop for Pinned {
        fn drop(&mut self) {
            draw_as(None);
            set_style(self.0);
            set_desktop_layout(None);
            lay_out_as(None);
        }
    }

    #[test]
    fn linux_native_buttons_show_only_what_the_desktop_layout_lists() {
        use Control::*;
        let _linux = Pinned::on(Platform::Linux);
        set_style(WindowButtons::Native);
        let lists = |left, right| {
            set_desktop_layout(Some(WindowButtonLayout {
                left: [left, None, None],
                right: [right, None, None],
            }));
        };

        lists(None, Some(WindowButton::Close));
        assert_eq!(
            placement(Platform::Linux, Spot::ArcSidebar, false, WindowFrame::OWN).spot,
            vec![Menu, Close]
        );

        lists(Some(WindowButton::Close), Some(WindowButton::Maximize));
        assert_eq!(
            captions(Platform::Linux, true, WindowFrame::OWN),
            vec![Close, Restore]
        );
    }

    fn desktop(left: &[WindowButton], right: &[WindowButton]) -> Option<WindowButtonLayout> {
        let side = |buttons: &[WindowButton]| {
            let mut slots = [None, None, None];
            for (slot, button) in slots.iter_mut().zip(buttons) {
                *slot = Some(*button);
            }
            slots
        };
        Some(WindowButtonLayout {
            left: side(left),
            right: side(right),
        })
    }

    const EVERY_SPOT: [Spot; 5] = [
        Spot::ArcSidebar,
        Spot::DiaSidebar,
        Spot::Strip,
        Spot::Bare,
        Spot::BareToolbar,
    ];

    #[test]
    fn linux_gnome_appmenu_close_draws_only_close_in_every_spot_and_utility_window() {
        use Control::*;
        let _linux = Pinned::on(Platform::Linux);
        set_style(WindowButtons::Native);
        set_desktop_layout(desktop(&[], &[WindowButton::Close]));

        for maximized in [false, true] {
            assert_eq!(
                captions(Platform::Linux, maximized, WindowFrame::OWN),
                vec![Close]
            );
        }
        for spot in EVERY_SPOT {
            let linux = placement(Platform::Linux, spot, false, WindowFrame::OWN);
            let drawn: Vec<Control> = linux.spot.iter().chain(&linux.corner).copied().collect();
            let expected = if spot == Spot::Bare {
                Vec::new()
            } else {
                vec![Menu, Close]
            };
            assert_eq!(drawn, expected, "{spot:?}");
        }
        let first_light = [20.0, 10.0];
        assert_eq!(
            utility_row_right(first_light, Platform::Linux, WindowFrame::OWN),
            first_light[0] - LINUX_METRICS.lead + LINUX_METRICS.button / 2.0
        );
    }

    #[test]
    fn linux_layout_listing_no_button_draws_what_hidden_draws() {
        let _linux = Pinned::on(Platform::Linux);
        for spot in EVERY_SPOT {
            for maximized in [false, true] {
                for full_screen in [false, true] {
                    set_style(WindowButtons::Hidden);
                    set_desktop_layout(None);
                    let hidden = placement(
                        Platform::Linux,
                        spot,
                        maximized,
                        WindowFrame::own(full_screen),
                    );
                    set_style(WindowButtons::Native);
                    set_desktop_layout(desktop(&[], &[]));
                    assert_eq!(
                        placement(
                            Platform::Linux,
                            spot,
                            maximized,
                            WindowFrame::own(full_screen)
                        ),
                        hidden,
                        "{spot:?} maximized {maximized} full screen {full_screen}"
                    );
                }
            }
        }
        assert_eq!(
            utility_row_right([20.0, 10.0], Platform::Linux, WindowFrame::OWN),
            0.0
        );
    }

    #[test]
    fn linux_native_buttons_keep_each_side_in_the_desktop_order() {
        use Control::*;
        use WindowButton as B;
        let _linux = Pinned::on(Platform::Linux);
        set_style(WindowButtons::Native);
        let draws = |left: &[B],
                     right: &[B],
                     maximized: bool,
                     leading: &[Control],
                     trailing: &[Control]| {
            set_desktop_layout(desktop(left, right));
            let case = format!("{left:?}:{right:?} maximized {maximized}");
            assert_eq!(
                sides(Platform::Linux, maximized, WindowFrame::OWN),
                Sides {
                    leading: leading.to_vec(),
                    trailing: trailing.to_vec(),
                },
                "{case}"
            );
            let mut all = leading.to_vec();
            all.extend(trailing);
            assert_eq!(
                captions(Platform::Linux, maximized, WindowFrame::OWN),
                all,
                "{case}"
            );
            assert_eq!(
                sides(Platform::Linux, maximized, WindowFrame::own(true)),
                Sides::default()
            );
        };
        draws(
            &[],
            &[B::Minimize, B::Close],
            false,
            &[],
            &[Minimize, Close],
        );
        draws(
            &[B::Close, B::Minimize],
            &[],
            false,
            &[Close, Minimize],
            &[],
        );
        draws(
            &[],
            &[B::Close, B::Maximize, B::Minimize],
            false,
            &[],
            &[Close, Maximize, Minimize],
        );
        draws(
            &[],
            &[B::Close, B::Maximize, B::Minimize],
            true,
            &[],
            &[Close, Restore, Minimize],
        );
        draws(
            &[B::Close],
            &[B::Minimize, B::Maximize],
            false,
            &[Close],
            &[Minimize, Maximize],
        );
        draws(
            &[B::Close],
            &[B::Maximize, B::Minimize],
            true,
            &[Close],
            &[Restore, Minimize],
        );
        draws(&[], &[B::Maximize], false, &[], &[Maximize]);
        draws(&[B::Maximize], &[], true, &[Restore], &[]);
    }

    fn placed(spot: Spot) -> Placement {
        placement(Platform::Linux, spot, false, WindowFrame::OWN)
    }

    fn assert_placed(case: &str, spot: Spot, [lead, row_end, corner]: [&[Control]; 3]) {
        let got = placed(spot);
        assert_eq!(got.spot, lead, "{case} {spot:?}: leading spot");
        assert_eq!(got.row_end, row_end, "{case} {spot:?}: row end");
        assert_eq!(got.corner, corner, "{case} {spot:?}: corner");
    }

    #[test]
    fn linux_left_layout_draws_its_buttons_where_the_traffic_lights_sit_in_its_order() {
        use Control::*;
        use WindowButton as B;
        let _linux = Pinned::on(Platform::Linux);
        set_style(WindowButtons::Native);
        set_desktop_layout(desktop(&[B::Close, B::Minimize], &[]));
        let case = "close,minimize:";
        assert_placed(case, Spot::ArcSidebar, [&[Close, Minimize], &[Menu], &[]]);
        assert!(placed(Spot::ArcSidebar).caption_row);
        for spot in [Spot::DiaSidebar, Spot::Strip] {
            assert_placed(case, spot, [&[Close, Minimize], &[], &[Menu]]);
        }
        assert_placed(
            case,
            Spot::BareToolbar,
            [&[], &[], &[Close, Minimize, Menu]],
        );
        assert_placed(case, Spot::Bare, [&[], &[], &[]]);
        for spot in EVERY_SPOT {
            assert!(!placed(spot).header_menu, "{spot:?}: the … is drawn");
        }
        assert_eq!(
            strip_peek_controls(Platform::Linux, false, WindowFrame::OWN, true),
            Vec::<Control>::new(),
            "the corner already holds the left group and the menu"
        );
        assert_eq!(
            strip_peek_controls(Platform::Linux, false, WindowFrame::OWN, false),
            vec![Close, Minimize, Menu]
        );
    }

    #[test]
    fn linux_reversed_right_layout_keeps_its_order_where_the_buttons_sit_today() {
        use Control::*;
        use WindowButton as B;
        let _linux = Pinned::on(Platform::Linux);
        set_style(WindowButtons::Native);
        set_desktop_layout(desktop(&[], &[B::Close, B::Maximize, B::Minimize]));
        let case = ":close,maximize,minimize";
        assert_placed(
            case,
            Spot::ArcSidebar,
            [&[Menu, Close, Maximize, Minimize], &[], &[]],
        );
        for spot in [Spot::DiaSidebar, Spot::Strip, Spot::BareToolbar] {
            assert_placed(case, spot, [&[], &[], &[Menu, Close, Maximize, Minimize]]);
        }
        assert_placed(case, Spot::Bare, [&[], &[], &[]]);
        assert_eq!(
            placement(Platform::Linux, Spot::BareToolbar, true, WindowFrame::OWN).corner,
            vec![Menu, Close, Restore, Minimize]
        );
    }

    #[test]
    fn linux_split_layout_draws_each_side_on_its_own_side_in_order() {
        use Control::*;
        use WindowButton as B;
        let _linux = Pinned::on(Platform::Linux);
        set_style(WindowButtons::Native);
        set_desktop_layout(desktop(&[B::Close], &[B::Minimize, B::Maximize]));
        let case = "close:minimize,maximize";
        assert_placed(
            case,
            Spot::ArcSidebar,
            [&[Close], &[Menu, Minimize, Maximize], &[]],
        );
        for spot in [Spot::DiaSidebar, Spot::Strip] {
            assert_placed(case, spot, [&[Close], &[], &[Menu, Minimize, Maximize]]);
        }
        assert_placed(
            case,
            Spot::BareToolbar,
            [&[], &[], &[Close, Menu, Minimize, Maximize]],
        );
        assert_placed(case, Spot::Bare, [&[], &[], &[]]);
        for spot in EVERY_SPOT {
            assert_eq!(
                placement(Platform::Linux, spot, false, WindowFrame::own(true)),
                Placement {
                    spot: if spot.bare() { Vec::new() } else { vec![Menu] },
                    ..Placement::default()
                },
                "{spot:?}: full screen keeps only the menu"
            );
        }
    }

    #[test]
    fn linux_left_buttons_clear_the_header_strip_and_right_group_at_every_sidebar_width() {
        use WindowButton as B;
        let _linux = Pinned::on(Platform::Linux);
        set_style(WindowButtons::Native);
        let all = [B::Close, B::Minimize, B::Maximize];
        for leading in 1..=3 {
            for trailing in 0..=(3 - leading) {
                let (left, right) = all.split_at(leading);
                set_desktop_layout(desktop(left, &right[..trailing]));
                let case = format!("{left:?}:{:?}", &right[..trailing]);
                let m = LINUX_METRICS;
                let first = lights::DIA_SIDEBAR_CENTERS[0];
                let last = control_center(first, leading - 1, WindowFrame::OWN);
                let leading_right = last[0] + m.button / 2.0;
                assert!(
                    control_center(first, 0, WindowFrame::OWN)[0] - m.button / 2.0 >= 0.0,
                    "{case}: inside the window"
                );
                let indicator = crate::sidebar::header::INDICATOR_X
                    + leading_overhang(Platform::Linux, Spot::DiaSidebar, WindowFrame::OWN);
                assert!(
                    leading_right + 4.0 <= indicator,
                    "{case}: the profile name starts after the left buttons at {leading_right}: {indicator}"
                );
                let strip_left = crate::sidebar::tab_strip::strip_left(WindowFrame::OWN, false)
                    + leading_overhang(Platform::Linux, Spot::Strip, WindowFrame::OWN);
                let strip_last =
                    control_center(lights::TOP_STRIP_CENTER, leading - 1, WindowFrame::OWN);
                assert!(
                    strip_last[0] + m.button / 2.0 + 4.0 <= strip_left,
                    "{case}: the tabs start after the left buttons"
                );
                for width in [
                    ardia_theme::layout::SIDEBAR_MIN_WIDTH,
                    ardia_theme::layout::DEFAULT_SIDEBAR_WIDTH,
                    320.0,
                ] {
                    let arc_last =
                        control_center(lights::ARC_CENTER, leading - 1, WindowFrame::OWN);
                    let ends = placed(Spot::ArcSidebar).row_end.len();
                    assert_eq!(ends, trailing + 1, "{case}");
                    let row_end = row_end_first(lights::ARC_CENTER, width, ends);
                    let row_end_right = row_end[0] + (ends - 1) as f32 * m.pitch + m.button / 2.0;
                    assert!(
                        arc_last[0] + m.button / 2.0 + 4.0 <= row_end[0] - m.button / 2.0,
                        "{case} at {width}: left group ends before the right group"
                    );
                    assert!(
                        row_end_right <= width - crate::sidebar::header::TOOLS_EDGE + 0.01,
                        "{case} at {width}: the right group ends inside the sidebar"
                    );
                }
            }
        }
        set_desktop_layout(desktop(&[], &all));
        assert_eq!(
            leading_overhang(Platform::Linux, Spot::DiaSidebar, WindowFrame::OWN),
            0.0
        );
        assert_eq!(
            leading_overhang(Platform::Linux, Spot::Strip, WindowFrame::OWN),
            0.0
        );
        set_desktop_layout(desktop(&all, &[]));
        assert!(leading_overhang(Platform::Linux, Spot::DiaSidebar, WindowFrame::OWN) > 0.0);
        assert_eq!(
            leading_overhang(Platform::Linux, Spot::DiaSidebar, WindowFrame::own(true)),
            0.0
        );
        assert_eq!(
            leading_overhang(Platform::Linux, Spot::ArcSidebar, WindowFrame::OWN),
            0.0
        );
        set_style(WindowButtons::TrafficLights);
        assert_eq!(
            leading_overhang(Platform::Linux, Spot::DiaSidebar, WindowFrame::OWN),
            0.0
        );
        set_style(WindowButtons::Native);
        assert_eq!(
            leading_overhang(Platform::Windows, Spot::DiaSidebar, WindowFrame::OWN),
            0.0
        );
    }

    #[test]
    fn linux_utility_windows_draw_the_desktop_order_left_group_first() {
        use Control::*;
        use WindowButton as B;
        let _linux = Pinned::on(Platform::Linux);
        set_style(WindowButtons::Native);
        for (left, right, expected) in [
            (&[B::Close, B::Minimize][..], &[][..], vec![Close, Minimize]),
            (
                &[][..],
                &[B::Close, B::Maximize, B::Minimize][..],
                vec![Close, Maximize, Minimize],
            ),
            (
                &[B::Close][..],
                &[B::Minimize, B::Maximize][..],
                vec![Close, Minimize, Maximize],
            ),
            (&[][..], &[][..], vec![]),
        ] {
            set_desktop_layout(desktop(left, right));
            assert_eq!(
                captions(Platform::Linux, false, WindowFrame::OWN),
                expected,
                "{left:?}:{right:?}"
            );
            let first_light = [20.0, 10.0];
            let right_edge = utility_row_right(first_light, Platform::Linux, WindowFrame::OWN);
            if expected.is_empty() {
                assert_eq!(right_edge, 0.0);
            } else {
                assert_eq!(
                    right_edge,
                    first_light[0] - LINUX_METRICS.lead
                        + (expected.len() - 1) as f32 * LINUX_METRICS.pitch
                        + LINUX_METRICS.button / 2.0
                );
            }
        }
    }

    #[test]
    fn linux_buttons_follow_the_desktop_layout_as_it_changes() {
        use Control::*;
        use WindowButton as B;
        let _linux = Pinned::on(Platform::Linux);
        set_style(WindowButtons::Native);
        set_desktop_layout(None);
        let all = vec![Minimize, Maximize, Close];
        assert_eq!(captions(Platform::Linux, false, WindowFrame::OWN), all);

        let close_only = desktop(&[], &[B::Close]);
        assert!(set_desktop_layout(close_only));
        assert_eq!(
            captions(Platform::Linux, false, WindowFrame::OWN),
            vec![Close]
        );
        assert!(!set_desktop_layout(close_only));

        assert!(set_desktop_layout(desktop(
            &[],
            &[B::Minimize, B::Maximize, B::Close]
        )));
        assert_eq!(captions(Platform::Linux, false, WindowFrame::OWN), all);

        assert!(set_desktop_layout(desktop(&[], &[])));
        assert!(captions(Platform::Linux, false, WindowFrame::OWN).is_empty());

        assert!(set_desktop_layout(None));
        assert_eq!(captions(Platform::Linux, false, WindowFrame::OWN), all);
    }

    #[test]
    fn only_linux_native_buttons_follow_the_desktop_layout() {
        use Control::*;
        let _linux = Pinned::on(Platform::Linux);
        set_desktop_layout(desktop(&[], &[WindowButton::Close]));
        for style in [
            WindowButtons::Native,
            WindowButtons::TrafficLights,
            WindowButtons::Hidden,
        ] {
            set_style(style);
            assert_eq!(
                captions(Platform::Windows, false, WindowFrame::OWN),
                vec![Minimize, Maximize, Close],
                "{style:?}"
            );
            assert!(
                captions(Platform::Mac, false, WindowFrame::OWN).is_empty(),
                "{style:?}"
            );
        }
        set_style(WindowButtons::TrafficLights);
        assert_eq!(
            captions(Platform::Linux, false, WindowFrame::OWN),
            vec![CloseLight, MinimizeLight, ZoomLight]
        );
    }

    #[test]
    fn linux_places_each_window_buttons_style_like_0_2_50_and_others_ignore_the_choice() {
        use Control::*;
        let _linux = Pinned::on(Platform::Linux);
        let menu_captions = vec![Menu, Minimize, Maximize, Close];
        let lights_set = vec![CloseLight, MinimizeLight, ZoomLight];
        let spots = [
            Spot::ArcSidebar,
            Spot::DiaSidebar,
            Spot::Strip,
            Spot::Bare,
            Spot::BareToolbar,
        ];
        for style in [
            WindowButtons::Native,
            WindowButtons::TrafficLights,
            WindowButtons::Hidden,
        ] {
            set_style(style);
            for spot in spots {
                assert_eq!(
                    placement(Platform::Mac, spot, false, WindowFrame::OWN),
                    Placement::default()
                );
                let windows = placement(Platform::Windows, spot, false, WindowFrame::OWN);
                if spot.bare() {
                    assert!(windows.spot.is_empty());
                } else {
                    assert_eq!(windows.spot, vec![Menu], "{style:?} {spot:?}");
                }
                assert!(windows.corner.is_empty());
                assert!(!windows.header_menu && !windows.caption_row);
                assert!(!wants_corner(Platform::Windows, spot, WindowFrame::OWN));
                assert_eq!(
                    wants_corner(Platform::Mac, spot, WindowFrame::OWN),
                    spot.bare()
                );
                let linux = placement(Platform::Linux, spot, false, WindowFrame::OWN);
                let sidebar = matches!(spot, Spot::ArcSidebar | Spot::DiaSidebar);
                let case = format!("{style:?} {spot:?}");
                match style {
                    WindowButtons::Native if spot == Spot::ArcSidebar => {
                        assert_eq!(linux.spot, menu_captions, "{case}");
                        assert!(linux.corner.is_empty() && linux.caption_row, "{case}");
                    }
                    WindowButtons::Native if spot == Spot::Bare => {
                        assert_eq!(linux, Placement::default(), "{case}");
                    }
                    WindowButtons::Native => {
                        assert!(linux.spot.is_empty(), "{case}");
                        assert_eq!(linux.corner, menu_captions, "{case}");
                        assert!(!linux.caption_row, "{case}");
                    }
                    WindowButtons::TrafficLights => {
                        assert_eq!(linux.caption_row, spot == Spot::ArcSidebar, "{case}");
                        let spot_lights = if spot.bare() {
                            Vec::new()
                        } else {
                            lights_set.clone()
                        };
                        assert_eq!(linux.spot, spot_lights, "{case}");
                        assert_eq!(linux.header_menu, sidebar, "{case}");
                        assert_eq!(
                            linux.corner,
                            if spot == Spot::Strip {
                                vec![Menu]
                            } else {
                                Vec::new()
                            },
                            "{case}"
                        );
                    }
                    WindowButtons::Hidden => {
                        assert!(linux.spot.is_empty(), "{case}");
                        assert_eq!(linux.header_menu, sidebar, "{case}");
                        assert_eq!(
                            linux.corner,
                            if spot == Spot::Strip {
                                vec![Menu]
                            } else {
                                Vec::new()
                            },
                            "{case}"
                        );
                    }
                }
                assert!(!linux.header_menu || linux.corner.is_empty(), "{case}");
                let keeps_toolbar_menu =
                    style == WindowButtons::Native && spot == Spot::BareToolbar;
                assert_eq!(
                    linux.header_menu || linux.spot.contains(&Menu) || linux.corner.contains(&Menu),
                    !spot.bare() || keeps_toolbar_menu,
                    "{case}: no floating menu when bare"
                );
                let full_screen = placement(Platform::Linux, spot, false, WindowFrame::own(true));
                assert_eq!(
                    full_screen,
                    Placement {
                        spot: if spot.bare() { Vec::new() } else { vec![Menu] },
                        ..Placement::default()
                    },
                    "{case}: full screen keeps only the menu, where it was before"
                );
            }
            assert_eq!(
                placement(Platform::Linux, Spot::BareToolbar, true, WindowFrame::OWN)
                    .corner
                    .contains(&Restore),
                style == WindowButtons::Native,
                "{style:?}"
            );
            assert_eq!(
                metrics_of(Platform::Linux, WindowFrame::OWN),
                if style == WindowButtons::TrafficLights {
                    LIGHT_METRICS
                } else {
                    LINUX_METRICS
                }
            );
        }
        assert_eq!(
            [CloseLight, MinimizeLight, ZoomLight].map(Control::area),
            [
                Some(WindowControlArea::Close),
                Some(WindowControlArea::Min),
                Some(WindowControlArea::Max)
            ]
        );
    }

    #[test]
    fn traffic_lights_sit_where_the_mac_draws_them_clear_of_the_sidebar_toggle() {
        let _linux = Pinned::on(Platform::Linux);
        set_style(WindowButtons::TrafficLights);
        for (index, mac) in lights::DIA_SIDEBAR_CENTERS.iter().enumerate() {
            let light = control_center(lights::DIA_SIDEBAR_CENTERS[0], index, WindowFrame::OWN);
            assert!((light[0] - mac[0]).abs() < 0.01, "{light:?} vs {mac:?}");
        }
        let last = control_center(lights::ARC_CENTER, 2, WindowFrame::OWN);
        let toggle_left =
            crate::sidebar::header::TOOLS_TOGGLE_X - crate::sidebar::header::TOOLS_PLATE / 2.0;
        assert!(last[0] + LIGHT / 2.0 <= toggle_left, "{last:?}");
    }

    #[test]
    fn linux_layouts_keep_the_corner_only_where_its_style_puts_buttons() {
        use ardia_state::model::EffectiveLayout;
        let _linux = Pinned::on(Platform::Linux);
        for style in [
            WindowButtons::Native,
            WindowButtons::TrafficLights,
            WindowButtons::Hidden,
        ] {
            set_style(style);
            for kind in [EffectiveLayout::Sidebar, EffectiveLayout::ArcSidebar] {
                let docked = hidden_layout(kind, 1.0, 0.0, true);
                assert!(docked.controls.is_some(), "{style:?} {kind:?}");
                let cornered = style == WindowButtons::Native && kind == EffectiveLayout::Sidebar;
                assert_eq!(
                    docked.caption_corner.is_some(),
                    cornered,
                    "{style:?} {kind:?}"
                );
                let room = toolbar_corner_room(&docked, Platform::Linux, docked.card.w);
                assert_eq!(
                    room,
                    if cornered { corner_room(4) } else { 0.0 },
                    "{style:?} {kind:?}"
                );
                let caption_row =
                    style != WindowButtons::Hidden && kind == EffectiveLayout::ArcSidebar;
                if kind == EffectiveLayout::ArcSidebar {
                    assert_eq!(
                        docked.header,
                        ardia_theme::layout::sidebar::HEADER
                            + if caption_row { CAPTION_ROW_HEIGHT } else { 0.0 },
                        "{style:?}"
                    );
                }
                let hidden = hidden_layout(kind, 0.0, 0.0, true);
                assert_eq!(
                    hidden.caption_corner.is_some(),
                    cornered,
                    "{style:?} {kind:?}: only a native toolbar keeps the corner; a bare page never does"
                );
                if kind == EffectiveLayout::Sidebar {
                    let peeking = hidden_layout(kind, 0.0, 1.0, true);
                    assert_eq!(
                        toolbar_corner_room(&hidden, Platform::Linux, hidden.card.w),
                        toolbar_corner_room(&peeking, Platform::Linux, peeking.card.w),
                        "{style:?}: toolbar corner room stays steady across sidebar peek"
                    );
                    assert_eq!(
                        toolbar_corner_room(&hidden, Platform::Linux, hidden.card.w),
                        room,
                        "{style:?}: toolbar corner room stays steady when sidebar hides"
                    );
                }
            }
        }
    }

    #[test]
    fn windows_keeps_only_the_menu_in_the_sidebar_and_draws_captions_in_the_strip() {
        assert!(controls(Platform::Mac, false, WindowFrame::OWN).is_empty());
        assert_eq!(
            controls(Platform::Windows, false, WindowFrame::OWN),
            vec![Control::Menu]
        );
        assert_eq!(
            controls(Platform::Windows, true, WindowFrame::OWN),
            vec![Control::Menu]
        );
        assert_eq!(
            controls(Platform::Windows, false, WindowFrame::own(true)),
            vec![Control::Menu],
            "full screen keeps the menu and drops the caption buttons"
        );
        assert_eq!(
            captions(Platform::Windows, false, WindowFrame::OWN),
            vec![Control::Minimize, Control::Maximize, Control::Close]
        );
        assert_eq!(
            captions(Platform::Windows, true, WindowFrame::OWN),
            vec![Control::Minimize, Control::Restore, Control::Close]
        );
        assert_eq!(
            [
                Control::Menu,
                Control::Minimize,
                Control::Maximize,
                Control::Restore,
                Control::Close
            ]
            .map(Control::label),
            ["Menu", "Minimize", "Maximize", "Restore Down", "Close"]
        );
        assert_eq!(
            [Control::Minimize, Control::Maximize, Control::Close].map(Control::area),
            [
                Some(WindowControlArea::Min),
                Some(WindowControlArea::Max),
                Some(WindowControlArea::Close)
            ]
        );
        let ink = CaptionInk::of_palette(
            &crate::look::Look::new(
                &ardia_state::BrowserState::default(),
                "strip",
                gpui::WindowAppearance::Light,
            )
            .p,
        );
        assert!(
            windows_caption_strip(false, WindowFrame::OWN, ink, removes_the_window(), 0.0)
                .is_some()
        );
        assert!(
            windows_caption_strip(false, WindowFrame::OWN, ink, removes_the_window(), 7.0)
                .is_some()
        );
        assert!(
            windows_caption_strip(true, WindowFrame::OWN, ink, removes_the_window(), 0.0).is_some()
        );
        assert!(
            windows_caption_strip(
                false,
                WindowFrame::own(true),
                ink,
                removes_the_window(),
                0.0
            )
            .is_none()
        );
    }

    #[test]
    fn the_window_controls_stay_inside_the_sidebar_and_clear_of_its_toggle() {
        let _windows = Pinned::on(Platform::Windows);
        let last = control_center(lights::ARC_CENTER, 3, WindowFrame::OWN);
        let toggle_left =
            crate::sidebar::header::TOOLS_TOGGLE_X - crate::sidebar::header::TOOLS_PLATE / 2.0;
        assert!(last[0] + BUTTON / 2.0 <= toggle_left, "{last:?}");
        let first = control_center(lights::ARC_CENTER, 0, WindowFrame::OWN);
        assert!(
            first[0] - BUTTON / 2.0 >= ardia_theme::layout::CARD_INSET,
            "{first:?}"
        );
    }

    #[test]
    fn a_peeking_horizontal_strip_makes_room_for_the_window_controls() {
        use crate::sidebar::tab_strip::{
            PEEK_CONTROLS_LEFT, PEEK_HEIGHT, peek_controls_first, peek_controls_room,
        };
        assert_eq!(peek_controls_room(0, WindowFrame::OWN), 0.0);
        let shown = controls(Platform::Windows, false, WindowFrame::OWN).len();
        let first = control_center(peek_controls_first(WindowFrame::OWN), 0, WindowFrame::OWN);
        let last = control_center(
            peek_controls_first(WindowFrame::OWN),
            shown - 1,
            WindowFrame::OWN,
        );
        assert!(first[0] - BUTTON / 2.0 >= PEEK_CONTROLS_LEFT, "{first:?}");
        assert!(
            last[0] + BUTTON / 2.0
                <= PEEK_CONTROLS_LEFT + peek_controls_room(shown, WindowFrame::OWN),
            "{last:?}"
        );
        assert_eq!(first[1], PEEK_HEIGHT / 2.0);
    }

    fn hidden_layout(
        kind: ardia_state::model::EffectiveLayout,
        dock: f32,
        peek: f32,
        has_sidebar: bool,
    ) -> crate::window::layout::ChromeLayout {
        crate::window::layout::chrome_layout(crate::window::layout::LayoutInput {
            dock,
            peek,
            has_sidebar,
            ..input_of(kind)
        })
    }

    #[test]
    fn windows_leaves_the_corner_free_and_reserves_the_toolbar_strip_without_a_sidebar_menu() {
        let _windows = Pinned::on(Platform::Windows);
        use ardia_state::model::EffectiveLayout;
        for (kind, has_sidebar, toolbar_strip) in [
            (EffectiveLayout::Sidebar, true, true),
            (EffectiveLayout::ArcSidebar, true, false),
            (EffectiveLayout::TopStrip, false, true),
            (EffectiveLayout::Sidebar, false, true),
        ] {
            let layout = hidden_layout(kind, 0.0, 0.0, has_sidebar);
            assert_eq!(layout.controls, None, "{kind:?}: no sidebar holds them");
            assert_eq!(layout.caption_corner, None, "{kind:?}: no corner controls");
            assert_eq!(
                layout.windows_strip.is_some(),
                toolbar_strip,
                "{kind:?} sidebar {has_sidebar}"
            );
            if let Some(strip) = layout.windows_strip {
                assert_eq!(
                    strip,
                    crate::window::layout::Rect::new(
                        layout.card.right() - WINDOWS_STRIP_WIDTH,
                        layout.card.y,
                        WINDOWS_STRIP_WIDTH,
                        WINDOWS_BUTTON_HEIGHT
                    ),
                    "{kind:?}"
                );
            }
            assert_eq!(
                toolbar_corner_room(&layout, Platform::Windows, layout.card.w),
                if toolbar_strip {
                    WINDOWS_STRIP_WIDTH
                } else {
                    0.0
                },
                "{kind:?}: the toolbar reserves the strip it hosts"
            );
            assert_eq!(
                toolbar_corner_room(&layout, Platform::Mac, layout.card.w),
                0.0,
                "{kind:?}: the Mac has no caption buttons to make room for"
            );
        }
    }

    #[test]
    fn windows_caption_buttons_reveal_only_in_the_arc_sidebar_and_reserve_the_toolbar_elsewhere() {
        let _windows = Pinned::on(Platform::Windows);
        use ardia_state::model::EffectiveLayout;
        for kind in [EffectiveLayout::Sidebar, EffectiveLayout::ArcSidebar] {
            for (name, dock, peek) in [
                ("docked", 1.0, 0.0),
                ("peeking", 0.0, 1.0),
                ("sliding", 0.5, 0.0),
            ] {
                let layout = hidden_layout(kind, dock, peek, true);
                if dock >= 1.0 || peek >= 1.0 {
                    assert!(layout.controls.is_some(), "{kind:?}: {name}");
                }
                assert_eq!(layout.caption_corner, None, "{kind:?}: {name}");
                assert_eq!(
                    layout.windows_strip.is_some(),
                    kind == EffectiveLayout::Sidebar,
                    "{kind:?}: {name} toolbar strip"
                );
                assert_eq!(
                    layout.caption_reveal_strip(),
                    None,
                    "{kind:?}: {name} starts hidden"
                );
            }
            let peeking = hidden_layout(kind, 0.0, 1.0, true);
            let hidden = hidden_layout(kind, 0.0, 0.0, true);
            assert_eq!(
                toolbar_corner_room(&peeking, Platform::Windows, peeking.card.w),
                toolbar_corner_room(&hidden, Platform::Windows, hidden.card.w),
                "{kind:?}: a floating sidebar leaves the toolbar in place"
            );
        }
        let strip = hidden_layout(EffectiveLayout::TopStrip, 1.0, 0.0, true);
        assert!(strip.controls.is_some());
        assert_eq!(strip.caption_corner, None, "a shown tab strip holds them");
        assert!(
            strip.windows_strip.is_some(),
            "a top strip hosts the controls"
        );
        let full_screen =
            crate::window::layout::chrome_layout(crate::window::layout::LayoutInput {
                full_screen: true,
                ..input_of(EffectiveLayout::Sidebar)
            });
        assert_eq!(full_screen.caption_corner, None, "full screen has none");
        assert_eq!(full_screen.windows_strip, None, "full screen has none");
        let page_full_screen =
            crate::window::layout::chrome_layout(crate::window::layout::LayoutInput {
                page_full_screen: true,
                ..input_of(EffectiveLayout::Sidebar)
            });
        assert_eq!(
            page_full_screen.caption_corner, None,
            "a full-screen page has none"
        );
        assert_eq!(page_full_screen.windows_strip, None);
    }

    #[test]
    fn windows_caption_strip_follows_the_card_through_side_panel_and_dock_reservations() {
        let _windows = Pinned::on(Platform::Windows);
        use ardia_state::model::EffectiveLayout;
        for kind in [EffectiveLayout::Sidebar, EffectiveLayout::TopStrip] {
            let mut layout = hidden_layout(kind, 1.0, 0.0, true);
            let before = layout.windows_strip.expect("the permanent caption strip");
            let (_, side) = layout.reserve_docks_and_side_panels([220.0, 0.0, 0.0, 0.0], 320.0);
            let side = side.expect("the side panel");
            let strip = layout
                .windows_strip
                .expect("the strip after reserving the side panel");
            assert_eq!(
                strip.y, layout.card.y,
                "{kind:?}: the strip keeps the card top"
            );
            assert_eq!(
                strip.right(),
                layout.card.right(),
                "{kind:?}: the strip follows the card"
            );
            assert!(
                strip.x < before.x,
                "{kind:?}: the side panel moves the strip left"
            );
            assert!(
                strip.right() <= side.x + 0.01,
                "{kind:?}: {strip:?} clears {side:?}"
            );
            assert_eq!(
                toolbar_corner_room(&layout, Platform::Windows, layout.card.w),
                WINDOWS_STRIP_WIDTH,
                "{kind:?}: the narrowed toolbar reserves the moved strip"
            );

            let mut top = hidden_layout(kind, 1.0, 0.0, true);
            let (rails, _) = top.reserve_docks_and_side_panels([0.0, 0.0, 180.0, 0.0], 0.0);
            let rail = rails[2].expect("the top rail");
            let strip = top
                .windows_strip
                .expect("the strip after reserving the top rail");
            assert_eq!(
                strip.y, top.card.y,
                "{kind:?}: the strip keeps the card top"
            );
            assert_eq!(
                strip.right(),
                top.card.right(),
                "{kind:?}: the strip follows the card"
            );
            assert!(
                strip.y >= rail.bottom() - 0.01,
                "{kind:?}: {strip:?} clears {rail:?}"
            );
        }
    }

    #[test]
    fn revealing_the_windows_captions_slides_the_arc_page_down_without_moving_the_sidebar() {
        let _windows = Pinned::on(Platform::Windows);
        use ardia_state::model::EffectiveLayout;
        let base = hidden_layout(EffectiveLayout::ArcSidebar, 1.0, 0.0, true);
        let before = base.card;
        let controls = base.controls;
        let lights = base.lights;
        let radius = base.frame.radius;
        assert_eq!(base.caption_reveal, 0.0);
        assert_eq!(base.caption_reveal_strip(), None);

        let mut half = base;
        half.apply_caption_reveal(0.5);
        let shift = (WINDOWS_BUTTON_HEIGHT - base.frame.inset) * 0.5;
        assert!((half.card.y - (before.y + shift)).abs() < 0.001);
        assert_eq!(half.card.x, before.x);
        assert_eq!(half.card.right(), before.right());
        assert_eq!(half.card.bottom(), before.bottom());
        assert_eq!(half.card.w, before.w);
        assert!((half.card.h - (before.h - shift)).abs() < 0.001);
        assert_eq!(half.frame.radius, radius);
        assert_eq!(half.sidebar, base.sidebar);
        assert_eq!(half.controls, controls);
        assert_eq!(half.lights, lights);
        let strip = half.caption_reveal_strip().expect("the reveal strip");
        assert_eq!(strip.x, before.x);
        assert_eq!(strip.y, 0.0);
        assert_eq!(strip.right(), base.width);
        assert_eq!(strip.h, half.card.y);

        let mut full = base;
        full.apply_caption_reveal(1.0);
        assert_eq!(full.card.y, WINDOWS_BUTTON_HEIGHT);
        assert_eq!(full.card.bottom(), before.bottom());
        assert_eq!(full.sidebar, base.sidebar);
        assert_eq!(full.controls, controls);
        let strip = full.caption_reveal_strip().expect("the revealed strip");
        assert_eq!(strip.h, WINDOWS_BUTTON_HEIGHT);
        assert_eq!(strip.x, before.x);
        assert_eq!(strip.right(), base.width);

        let mut trailing =
            crate::window::layout::chrome_layout(crate::window::layout::LayoutInput {
                trailing: true,
                dock: 1.0,
                ..input_of(EffectiveLayout::ArcSidebar)
            });
        let sidebar = trailing.sidebar.expect("a trailing sidebar");
        trailing.apply_caption_reveal(1.0);
        let strip = trailing.caption_reveal_strip().expect("the trailing strip");
        assert_eq!(strip.right(), trailing.card.right());
        assert!(strip.right() <= sidebar.x, "{strip:?} {sidebar:?}");
        assert_eq!(strip.h, WINDOWS_BUTTON_HEIGHT);

        let mut toolbar = hidden_layout(EffectiveLayout::Sidebar, 1.0, 0.0, true);
        let card = toolbar.card;
        toolbar.apply_caption_reveal(1.0);
        assert_eq!(toolbar.caption_reveal, 0.0);
        assert_eq!(toolbar.caption_reveal_strip(), None);
        assert_eq!(toolbar.card, card);
    }

    fn input_of(kind: ardia_state::model::EffectiveLayout) -> crate::window::layout::LayoutInput {
        crate::window::layout::LayoutInput::for_tests(kind)
    }

    #[test]
    fn page_overlays_keep_the_page_corner_where_no_corner_plate_is_drawn() {
        use crate::content::find_bar::{FIND_TOP, find_bar_rect};
        use crate::content::split_view::MIN_PANE_POINTS;
        use crate::window::layout::{LayoutInput, Rect, chrome_layout};
        use ardia_state::model::EffectiveLayout;
        use gpui::WindowButton::{Close, Maximize, Minimize};
        let _pinned = Pinned::on(Platform::Windows);
        let none = [None, None, None];
        for (platform, buttons) in [
            (Platform::Windows, None),
            (
                Platform::Linux,
                Some(WindowButtonLayout {
                    left: none,
                    right: [Some(Minimize), Some(Maximize), Some(Close)],
                }),
            ),
            (
                Platform::Linux,
                Some(WindowButtonLayout {
                    left: [Some(Close), None, None],
                    right: [Some(Minimize), Some(Maximize), None],
                }),
            ),
            (
                Platform::Linux,
                Some(WindowButtonLayout {
                    left: none,
                    right: [Some(Close), None, None],
                }),
            ),
            (
                Platform::Linux,
                Some(WindowButtonLayout {
                    left: [Some(Close), Some(Minimize), Some(Maximize)],
                    right: none,
                }),
            ),
        ] {
            draw_as(Some(platform));
            set_style(WindowButtons::Native);
            lay_out_as(Some(buttons));
            for width in (500..=1800).step_by(20) {
                for trailing in [false, true] {
                    let input = LayoutInput {
                        width: width as f32,
                        trailing,
                        ..input_of(EffectiveLayout::ArcSidebar)
                    };
                    let case =
                        format!("{platform:?} {buttons:?} width {width} trailing {trailing}");
                    let layout = chrome_layout(input);
                    let plate = page_corner_plate(&layout);
                    assert_eq!(plate, None, "{case}: no platform draws a corner plate");
                    for (name, covered) in [
                        ("docked", LayoutInput { dock: 1.0, ..input }),
                        (
                            "toolbar",
                            LayoutInput {
                                layout: EffectiveLayout::Sidebar,
                                ..input
                            },
                        ),
                        (
                            "full screen",
                            LayoutInput {
                                full_screen: true,
                                ..input
                            },
                        ),
                    ] {
                        assert_eq!(
                            page_corner_plate(&chrome_layout(covered)),
                            None,
                            "{case} {name}: no plate to clear"
                        );
                    }
                    let page = layout.page();
                    let gap = layout.frame.split_gap;
                    let half_w = (page.w - gap) / 2.0;
                    let half_h = (page.h - gap) / 2.0;
                    for pane in [
                        page,
                        Rect::new(page.x, page.y, half_w, page.h),
                        Rect::new(page.right() - half_w, page.y, half_w, page.h),
                        Rect::new(page.x, page.y, page.w, half_h),
                        Rect::new(page.x, page.bottom() - half_h, page.w, half_h),
                        Rect::new(
                            page.right() - MIN_PANE_POINTS,
                            page.y,
                            MIN_PANE_POINTS,
                            page.h,
                        ),
                    ] {
                        let bar = find_bar_rect(pane, plate);
                        assert_eq!(
                            bar,
                            find_bar_rect(pane, None),
                            "{case}: {pane:?} keeps its find bar in the page corner"
                        );
                        assert_eq!(
                            bar.y,
                            pane.y + FIND_TOP,
                            "{case}: {bar:?} stays {FIND_TOP} pt under {pane:?}"
                        );
                    }
                }
            }
        }
        draw_as(Some(Platform::Mac));
        let mac = chrome_layout(input_of(EffectiveLayout::ArcSidebar));
        assert_eq!(page_corner_plate(&mac), None, "macOS draws no plate");
    }

    #[test]
    fn corner_captions_draw_nothing_on_windows() {
        let _windows = Pinned::on(Platform::Windows);
        use ardia_state::model::EffectiveLayout;
        let count = captions(Platform::Windows, false, WindowFrame::OWN).len();
        assert_eq!(count, CAPTION_COUNT);
        let arc = hidden_layout(EffectiveLayout::ArcSidebar, 0.0, 0.0, true);
        assert_eq!(arc.caption_corner, None);
        assert_eq!(arc.toolbar, 0.0);
        assert_eq!(corner_plate(&arc, count), None);
        assert_eq!(corner_plate(&arc, 0), None);
        assert_eq!(corner_room(0), 0.0);
    }

    #[test]
    fn windows_slides_the_sidebar_menu_without_corner_controls() {
        let _windows = Pinned::on(Platform::Windows);
        use ardia_state::model::EffectiveLayout;
        for kind in [EffectiveLayout::Sidebar, EffectiveLayout::ArcSidebar] {
            for trailing in [false, true] {
                for step in 0..=100 {
                    let t = step as f32 / 100.0;
                    for (dock, peek) in [(t, 0.0), (0.0, t)] {
                        let layout = crate::window::layout::chrome_layout(
                            crate::window::layout::LayoutInput {
                                dock,
                                peek,
                                trailing,
                                ..input_of(kind)
                            },
                        );
                        let case = format!("{kind:?} trailing {trailing} dock {dock} peek {peek}");
                        assert_eq!(
                            layout.caption_corner, None,
                            "{case}: Windows draws no shell caption buttons"
                        );
                        if let Some(spot) = layout.controls {
                            let first = control_center(spot, 0, WindowFrame::OWN);
                            assert!(
                                first[0] - BUTTON / 2.0 >= 0.0
                                    && first[0] + BUTTON / 2.0 <= layout.width,
                                "{case}: the sidebar menu is on screen: {first:?}"
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn an_open_side_panel_moves_the_corner_caption_buttons_off_its_header() {
        let _linux = Pinned::on(Platform::Linux);
        set_style(WindowButtons::Native);
        set_desktop_layout(None);
        use ardia_state::model::EffectiveLayout;
        let mut layout = hidden_layout(EffectiveLayout::Sidebar, 0.0, 0.0, true);
        let panel_room = 320.0;
        layout.reserve_side_panel_room(panel_room);
        let corner = layout.caption_corner.expect("a corner");
        assert_eq!(corner[0], layout.card.right());
        let count = corner_controls_in(&layout, Platform::Linux, false, WindowFrame::OWN).len();
        let first = corner_first(corner, count);
        let m = caption_metrics_of(Platform::Linux);
        let close_right = first[0] + (count - 1) as f32 * m.pitch + m.button / 2.0;
        assert!(
            close_right <= layout.card.right(),
            "close stays left of the side panel at {}: {close_right}",
            layout.card.right()
        );
        assert!(
            toolbar_corner_room(&layout, Platform::Linux, layout.card.w) > 0.0,
            "the narrowed toolbar still makes room"
        );
        assert_eq!(
            corner_plate(&layout, count),
            None,
            "Linux keeps the corner buttons without a plate"
        );
        let arc = hidden_layout(EffectiveLayout::ArcSidebar, 0.0, 0.0, true);
        assert_eq!(
            arc.caption_corner, None,
            "a bare ArcSidebar draws no corner buttons"
        );
    }

    #[test]
    fn dock_rails_move_the_corner_caption_buttons_with_the_card() {
        use crate::window::layout::Rect;
        use ardia_state::model::EffectiveLayout;
        let _linux = Pinned::on(Platform::Linux);
        set_style(WindowButtons::Native);
        set_desktop_layout(None);
        for kind in [
            EffectiveLayout::Sidebar,
            EffectiveLayout::ArcSidebar,
            EffectiveLayout::TopStrip,
        ] {
            let bare = hidden_layout(kind, 0.0, 0.0, true);
            if kind == EffectiveLayout::ArcSidebar {
                assert_eq!(
                    bare.caption_corner, None,
                    "{kind:?}: a bare page draws no corner buttons"
                );
                continue;
            }
            let rest = bare.caption_corner.expect("a corner");
            let count = corner_controls_in(&bare, Platform::Linux, false, WindowFrame::OWN).len();
            let m = caption_metrics_of(Platform::Linux);
            for (docks, side_room) in [
                ([0.0, 260.0, 0.0, 0.0], 0.0),
                ([0.0, 0.0, 220.0, 0.0], 0.0),
                ([220.0, 260.0, 220.0, 160.0], 0.0),
                ([220.0, 260.0, 220.0, 160.0], 372.0),
            ] {
                let mut layout = bare;
                let (rails, side) = layout.reserve_docks_and_side_panels(docks, side_room);
                let case = format!("{kind:?}, docks {docks:?}, side room {side_room}");
                let corner = layout.caption_corner.expect("a corner");
                assert!(
                    (corner[0] - layout.card.right()).abs() < 0.01,
                    "{case}: {corner:?}"
                );
                assert!(
                    ((corner[1] - layout.card.y) - (rest[1] - bare.card.y)).abs() < 0.01,
                    "{case}: the corner stays on the toolbar row: {corner:?}"
                );
                let first = corner_first(corner, count);
                let buttons = Rect::new(
                    first[0] - m.button / 2.0,
                    corner[1] - m.height / 2.0,
                    (count - 1) as f32 * m.pitch + m.button,
                    m.height,
                );
                for covering in rails.into_iter().chain([side]).flatten() {
                    let across = buttons.right().min(covering.right()) - buttons.x.max(covering.x);
                    let down = buttons.bottom().min(covering.bottom()) - buttons.y.max(covering.y);
                    assert!(
                        across.min(down) <= 0.0,
                        "{case}: the corner buttons {buttons:?} sit on {covering:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn only_linux_corner_buttons_over_a_peeking_right_sidebar_take_header_room() {
        use crate::sidebar::header_room::corner_over_peek;
        use crate::window::layout::{LayoutInput, chrome_layout};
        let layout = |peek| {
            chrome_layout(LayoutInput {
                trailing: true,
                dock: 0.0,
                peek,
                ..input_of(ardia_state::model::EffectiveLayout::Sidebar)
            })
        };
        let _pinned = Pinned::on(Platform::Windows);
        for peek in [0.1, 0.5, 1.0] {
            assert_eq!(corner_over_peek(&layout(peek)), None, "Windows, {peek}");
        }
        draw_as(Some(Platform::Linux));
        set_style(WindowButtons::Native);
        lay_out_as(Some(Some(WindowButtonLayout {
            left: [Some(WindowButton::Close), None, None],
            right: [
                Some(WindowButton::Minimize),
                Some(WindowButton::Maximize),
                None,
            ],
        })));
        assert_eq!(corner_over_peek(&layout(0.0)), None, "no peek");
        let settled = corner_over_peek(&layout(1.0));
        assert!(settled.is_some());
        assert_eq!(corner_over_peek(&layout(0.1)), settled, "mid-slide");
        let downloads = crate::popovers::downloads::button_rect_in(&layout(1.0), false, false)
            .expect("the header button");
        assert!(downloads.right() <= corner_left(&layout(1.0), Platform::Linux).expect("a corner"));
        let mut beside_panel = layout(1.0);
        beside_panel.reserve_side_panel_room(369.0);
        assert_eq!(corner_over_peek(&beside_panel), None, "side panel open");
    }

    #[test]
    fn the_strip_peek_keeps_only_the_menu_while_the_corner_holds_the_captions() {
        assert_eq!(
            strip_peek_controls(Platform::Windows, false, WindowFrame::OWN, true),
            vec![Control::Menu]
        );
        assert_eq!(
            strip_peek_controls(Platform::Windows, false, WindowFrame::OWN, false),
            controls(Platform::Windows, false, WindowFrame::OWN)
        );
        let _linux = Pinned::on(Platform::Linux);
        for (style, corner_holds, peek) in [
            (WindowButtons::Native, true, Vec::new()),
            (
                WindowButtons::Native,
                false,
                vec![
                    Control::Menu,
                    Control::Minimize,
                    Control::Maximize,
                    Control::Close,
                ],
            ),
            (WindowButtons::Hidden, false, vec![Control::Menu]),
            (
                WindowButtons::TrafficLights,
                false,
                vec![
                    Control::CloseLight,
                    Control::MinimizeLight,
                    Control::ZoomLight,
                    Control::Menu,
                ],
            ),
        ] {
            set_style(style);
            assert_eq!(
                strip_peek_controls(Platform::Linux, false, WindowFrame::OWN, corner_holds),
                peek,
                "{style:?} corner {corner_holds}: the strip peek keeps every button the corner doesn't draw, without doubling"
            );
        }
        assert_eq!(
            captions(Platform::Windows, false, WindowFrame::OWN).len(),
            CAPTION_COUNT
        );
    }

    #[test]
    fn windows_strip_peek_items_keep_their_padding_without_corner_caption_buttons() {
        let _windows = Pinned::on(Platform::Windows);
        use ardia_state::model::EffectiveLayout;
        let layout = hidden_layout(EffectiveLayout::TopStrip, 0.0, 0.0, false);
        assert_eq!(corner_left(&layout, Platform::Windows), None);
        let body_right = layout.resting_strip_peek().right();
        assert_eq!(
            strip_body_right(&layout, Platform::Windows, body_right, 8.0),
            8.0
        );
        assert_eq!(
            strip_body_right(&layout, Platform::Mac, body_right, 8.0),
            8.0
        );
    }

    #[test]
    fn corner_caption_buttons_take_the_toolbar_ink_on_a_coloured_toolbar() {
        let look = crate::look::Look::new(
            &ardia_state::BrowserState::default(),
            "corner",
            gpui::WindowAppearance::Light,
        );
        for (name, site) in [
            ("dark", ardia_theme::RgbaColor::new(0.08, 0.09, 0.14, 1.0)),
            ("light", ardia_theme::RgbaColor::new(0.97, 0.95, 0.86, 1.0)),
            (
                "saturated",
                ardia_theme::RgbaColor::new(0.80, 0.10, 0.20, 1.0),
            ),
        ] {
            let toolbar = crate::content::toolbar::site_ink(site);
            let fill = toolbar.fill.expect("a site toolbar has a fill");
            let ink = corner_caption_ink(&toolbar, false, &look.p);
            assert_eq!(ink, CaptionInk::of_toolbar(&toolbar), "{name}");
            assert!(
                contrast(ink.icon, fill) >= 3.0,
                "{name}: caption glyphs read on the toolbar: {}",
                contrast(ink.icon, fill)
            );
        }
        let toolbar =
            crate::content::toolbar::site_ink(ardia_theme::RgbaColor::new(0.08, 0.09, 0.14, 1.0));
        assert_eq!(
            corner_caption_ink(&toolbar, true, &look.p),
            CaptionInk::of_palette(&look.p),
            "on the plate over the page they keep the window's own ink"
        );
    }

    #[test]
    fn a_side_panel_wider_than_a_narrow_window_keeps_the_caption_buttons_on_screen() {
        let _linux = Pinned::on(Platform::Linux);
        set_style(WindowButtons::Native);
        set_desktop_layout(None);
        use ardia_state::model::EffectiveLayout;
        let mut layout = crate::window::layout::chrome_layout(crate::window::layout::LayoutInput {
            width: 500.0,
            ..input_of(EffectiveLayout::Sidebar)
        });
        layout.reserve_side_panel_room(600.0);
        let corner = layout.caption_corner.expect("a corner");
        let count = corner_controls_in(&layout, Platform::Linux, false, WindowFrame::OWN).len();
        let first = corner_first(corner, count);
        let m = caption_metrics_of(Platform::Linux);
        let close_right = first[0] + (count - 1) as f32 * m.pitch + m.button / 2.0;
        assert!(
            first[0] - m.button / 2.0 >= 0.0 && close_right <= layout.width,
            "Sidebar: {first:?}..{close_right} inside 0..{}",
            layout.width
        );
        let mut arc = crate::window::layout::chrome_layout(crate::window::layout::LayoutInput {
            width: 500.0,
            ..input_of(EffectiveLayout::ArcSidebar)
        });
        arc.reserve_side_panel_room(600.0);
        assert_eq!(
            arc.caption_corner, None,
            "ArcSidebar draws no corner buttons"
        );
    }

    #[test]
    fn replacement_toolbars_stop_short_of_the_corner_caption_buttons() {
        let _linux = Pinned::on(Platform::Linux);
        set_style(WindowButtons::Native);
        set_desktop_layout(None);
        use ardia_state::model::EffectiveLayout;
        let layout = hidden_layout(EffectiveLayout::Sidebar, 0.0, 0.0, true);
        let corner = layout.caption_corner.expect("a corner");
        let count = corner_controls_in(&layout, Platform::Linux, false, WindowFrame::OWN).len();
        let m = caption_metrics_of(Platform::Linux);
        let minimize_left = corner_first(corner, count)[0] - m.button / 2.0;
        let edge = crate::content::developer_bar::BUTTON_INSET;
        let padded = bar_trailing_edge(&layout, Platform::Linux, layout.card.w, edge);
        assert!(
            layout.card.right() - padded <= minimize_left - CORNER_GAP + 0.01,
            "a bar's trailing items end left of minimize"
        );
        assert_eq!(
            bar_trailing_edge(&layout, Platform::Mac, layout.card.w, edge),
            edge
        );
    }

    #[test]
    fn a_keyboard_opened_menu_hangs_under_its_button_at_any_interface_scale() {
        let before = crate::scale::current();
        for wanted in [1.0, 1.25, 0.875] {
            crate::scale::set(wanted);
            let scale = crate::scale::current();
            let anchor = menu_anchor([30.0, 20.0], [100.0, 4.0]);
            assert_eq!(anchor.x, gpui::px((130.0 - BUTTON / 2.0) * scale));
            assert_eq!(anchor.y, gpui::px((24.0 + BUTTON / 2.0) * scale));
        }
        crate::scale::set(before);
    }

    #[gpui::test]
    fn closing_the_app_menu_any_way_gives_keyboard_focus_back(cx: &mut gpui::TestAppContext) {
        use crate::msg::{MenuTarget, Msg};
        let browser = crate::tests::support::Browser::open(cx);
        let send = |cx: &mut gpui::TestAppContext, msg: Msg| {
            browser
                .handle
                .update(cx, |view, window, cx| view.handle(msg, window, cx))
                .expect("the window is open");
            browser.redraw(cx);
            cx.run_until_parked();
        };
        let root_focused = |cx: &mut gpui::TestAppContext| {
            browser
                .handle
                .update(cx, |view, window, cx| {
                    window.focused(cx) == Some(view.focus.clone())
                })
                .expect("the window is open")
        };
        browser
            .handle
            .update(cx, |view, window, cx| window.focus(&view.focus, cx))
            .expect("the window is open");
        cx.run_until_parked();
        assert!(root_focused(cx));
        for close in [Msg::CloseOverlays, Msg::Menu(None)] {
            send(
                cx,
                Msg::Menu(Some((
                    MenuTarget::App,
                    gpui::point(gpui::px(40.0), gpui::px(40.0)),
                ))),
            );
            assert!(!root_focused(cx), "the app menu takes keyboard focus");
            send(cx, close.clone());
            assert!(root_focused(cx), "focus comes back after {close:?}");
        }
    }

    fn luminance(color: Hsla) -> f32 {
        let rgba = color.to_rgb();
        let channel = |value: f32| {
            if value <= 0.03928 {
                value / 12.92
            } else {
                ((value + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * channel(rgba.r) + 0.7152 * channel(rgba.g) + 0.0722 * channel(rgba.b)
    }

    fn contrast(a: Hsla, b: Hsla) -> f32 {
        let (light, dark) = {
            let (a, b) = (luminance(a), luminance(b));
            if a > b { (a, b) } else { (b, a) }
        };
        (light + 0.05) / (dark + 0.05)
    }

    #[test]
    fn a_full_screen_utility_window_draws_no_caption_buttons() {
        let look = crate::look::Look::new(
            &ardia_state::BrowserState::default(),
            "utility",
            gpui::WindowAppearance::Light,
        );
        let drawn = |full_screen: bool| {
            caption_buttons(
                [0.0, 0.0],
                &look.p,
                Platform::Windows,
                false,
                WindowFrame::own(full_screen),
                removes_the_window(),
            )
            .len()
        };
        assert_eq!(drawn(false), 3);
        assert_eq!(
            drawn(true),
            0,
            "full screen hides minimize, maximize and close"
        );
    }

    #[test]
    fn windows_caption_strip_metrics_and_close_colors_match_the_native_frame() {
        assert_eq!(WINDOWS_BUTTON_WIDTH, 46.0);
        assert_eq!(WINDOWS_BUTTON_HEIGHT, 32.0);
        assert_eq!(WINDOWS_STRIP_WIDTH, 138.0);
        assert_eq!(
            close_hover_fill(),
            hsla(ardia_theme::tokens::system::WINDOWS_CLOSE_HOVER)
        );
        assert_eq!(
            close_pressed_fill(),
            hsla(ardia_theme::tokens::system::WINDOWS_CLOSE_PRESSED)
        );
    }

    #[test]
    fn a_hovered_or_pressed_close_button_shows_a_white_glyph_at_readable_contrast() {
        assert!(contrast(hsla(ardia_theme::RgbaColor::WHITE), close_hover_fill()) >= 4.5);
        assert!(contrast(hsla(ardia_theme::RgbaColor::WHITE), close_pressed_fill()) >= 4.5);
    }

    #[gpui::test]
    fn the_menu_button_opens_the_app_menu_on_windows_and_linux(cx: &mut gpui::TestAppContext) {
        for platform in [Platform::Windows, Platform::Linux] {
            let _pin = Pinned::on(platform);
            let browser = crate::tests::support::Browser::open_on(cx, platform);
            let button = browser
                .bounds(cx, "app-menu")
                .expect("the menu button is drawn");
            let header = browser
                .bounds(cx, "sidebar-header")
                .expect("the sidebar header is drawn");
            let in_corner = browser
                .bounds(cx, "caption-corner")
                .is_some_and(|corner| corner.contains(&button.center()));
            assert!(
                header.contains(&button.center()) || in_corner,
                "{platform:?}: {button:?} in {header:?} or the corner"
            );
            browser.click(cx, "app-menu");
            let menu = browser.view(cx, |view| view.ui.menu.clone());
            assert!(
                matches!(menu, Some((crate::msg::MenuTarget::App, _))),
                "{platform:?}: the app menu opens: {menu:?}"
            );
        }
    }

    #[gpui::test]
    fn tab_from_the_window_reaches_the_menu_button_on_windows_and_linux(
        cx: &mut gpui::TestAppContext,
    ) {
        use crate::msg::{MenuTarget, Msg};
        for platform in [Platform::Windows, Platform::Linux] {
            let _pin = Pinned::on(platform);
            let browser = crate::tests::support::Browser::open_on(cx, platform);
            browser.redraw(cx);
            for keys in ["tab", "shift-tab"] {
                browser
                    .handle
                    .update(cx, |view, window, cx| window.focus(&view.focus, cx))
                    .expect("the window is open");
                cx.run_until_parked();
                assert!(
                    browser.tab_to_app_menu(cx, keys),
                    "{platform:?}: {keys} reaches the menu"
                );
                browser.press_and_release(cx, "enter");
                assert!(
                    matches!(
                        browser.view(cx, |view| view.ui.menu.clone()),
                        Some((MenuTarget::App, _))
                    ),
                    "{platform:?}: Enter opens the menu"
                );
                browser
                    .handle
                    .update(cx, |view, window, cx| {
                        view.handle(Msg::Menu(None), window, cx)
                    })
                    .expect("the window is open");
                browser.redraw(cx);
            }
        }
    }

    #[gpui::test]
    fn escape_from_the_menu_button_returns_focus_to_the_page(cx: &mut gpui::TestAppContext) {
        let _pin = Pinned::on(Platform::Linux);
        let browser = crate::tests::support::Browser::open_on(cx, Platform::Linux);
        browser.redraw(cx);
        browser
            .handle
            .update(cx, |view, window, cx| window.focus(&view.focus, cx))
            .expect("the window is open");
        cx.run_until_parked();
        browser.keys(cx, "tab");
        let on_root = browser
            .handle
            .update(cx, |view, window, cx| {
                window.focused(cx) == Some(view.focus.clone())
            })
            .expect("the window is open");
        assert!(!on_root, "Tab moves focus onto a chrome control");
        let sharing = crate::tests::sharing::on("escape-from-chrome");
        browser.keys(cx, "escape");
        assert!(
            sharing.taken("page_focus_returns_to_page") >= 1,
            "Escape from a focused chrome control gives focus back to the page"
        );
    }

    #[gpui::test]
    fn pressing_a_caption_button_never_starts_a_window_drag(cx: &mut gpui::TestAppContext) {
        let _pin = Pinned::on(Platform::Windows);
        let _clock = crate::tests::support::SteppedClock::start();
        let sharing = crate::tests::sharing::on("caption-buttons-no-drag");
        let browser = crate::tests::support::Browser::open_on(cx, Platform::Windows);
        browser.redraw(cx);
        let viewport = browser
            .handle
            .update(cx, |_, window, _| window.viewport_size())
            .expect("the window is open");
        let mut visual = gpui::VisualTestContext::from_window(browser.handle.into(), cx);
        visual.simulate_mouse_move(
            gpui::point(viewport.width - gpui::px(1.0), gpui::px(1.0)),
            None,
            gpui::Modifiers::none(),
        );
        visual.run_until_parked();
        crate::sidebar::motion_clock::advance(
            crate::window::caption_drawer::OPEN_DURATION + std::time::Duration::from_millis(20),
        );
        browser.redraw(cx);
        let _ = sharing.taken("window_drags_native");
        for selector in [
            "caption-minimize",
            "caption-maximize",
            "caption-close",
            "app-menu",
        ] {
            let bounds = browser
                .bounds(cx, selector)
                .unwrap_or_else(|| panic!("{selector} is drawn"));
            let mut visual = gpui::VisualTestContext::from_window(browser.handle.into(), cx);
            visual.simulate_mouse_down(
                bounds.center(),
                gpui::MouseButton::Left,
                gpui::Modifiers::none(),
            );
            visual.simulate_mouse_up(
                bounds.center(),
                gpui::MouseButton::Left,
                gpui::Modifiers::none(),
            );
            visual.run_until_parked();
            assert_eq!(
                sharing.taken("window_drags_native"),
                0,
                "{selector} started a window drag"
            );
        }
    }

    #[test]
    fn a_window_the_desktop_titles_places_controls_as_hidden_does_and_only_on_linux() {
        let _linux = Pinned::on(Platform::Linux);
        let titled = WindowFrame {
            full_screen: false,
            titled_by_desktop: true,
        };
        for spot in [
            Spot::ArcSidebar,
            Spot::DiaSidebar,
            Spot::Strip,
            Spot::Bare,
            Spot::BareToolbar,
        ] {
            for maximized in [false, true] {
                set_style(WindowButtons::Hidden);
                let hidden = placement(Platform::Linux, spot, maximized, WindowFrame::OWN);
                for style in [
                    WindowButtons::Native,
                    WindowButtons::TrafficLights,
                    WindowButtons::Hidden,
                ] {
                    set_style(style);
                    let case = format!("{style:?} {spot:?} maximized {maximized}");
                    assert_eq!(
                        placement(Platform::Linux, spot, maximized, titled),
                        hidden,
                        "{case}"
                    );
                    assert_eq!(
                        placement(Platform::Windows, spot, maximized, titled),
                        placement(Platform::Windows, spot, maximized, WindowFrame::OWN),
                        "{case}: Windows keeps its buttons"
                    );
                }
            }
        }
        use crate::sidebar::tab_strip::{peek_controls_first, peek_controls_room};
        set_style(WindowButtons::Hidden);
        let hidden = (
            spot_metrics(WindowFrame::OWN),
            peek_controls_first(WindowFrame::OWN),
            peek_controls_room(1, WindowFrame::OWN),
            leading_overhang(Platform::Linux, Spot::Strip, WindowFrame::OWN),
        );
        set_style(WindowButtons::TrafficLights);
        assert_eq!(
            (
                spot_metrics(titled),
                peek_controls_first(titled),
                peek_controls_room(1, titled),
                leading_overhang(Platform::Linux, Spot::Strip, titled),
            ),
            hidden,
            "the menu a titled window keeps is sized and spaced as Hidden's"
        );
        assert_ne!(spot_metrics(WindowFrame::OWN), hidden.0);
    }
}
