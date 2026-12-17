use crate::primitives::theme_bridge::hsla;
use ardia_theme::tokens::SHADE;
use std::sync::Arc;

use crate::popovers::drawn_anchor;
use crate::scale::px;
use ardia_state::shortcuts::Platform;
use ardia_state::windows::WindowKind;
use ardia_theme::layout::{lights, sidebar};
use gpui::{
    AnyElement, App, Element, FontWeight, GlobalElementId, InspectorElementId, LayoutId,
    MouseButton, ParentElement, Pixels, SharedString, Styled, TextRun, Window, div, prelude::*,
};

use crate::content::find_bar::with_shortcut;
use crate::content::nav_buttons::{HistoryButton, NavPlace, ReloadButton, back_msgs, history_of};
use crate::keybindings::hint;
use crate::msg::{MenuTarget, Msg};
use crate::primitives::a11y::Accessible;
use crate::primitives::controls::{IconButton, tooltip};
use crate::primitives::icons::{Icon, icon};
use crate::window::caption_buttons::strip_slot_empty;
use crate::window::chrome::Chrome;
use crate::window::page_overlays::HistoryDirection;

mod downloads_button;
mod press_to_drag;
pub mod window_menu;

pub use crate::sidebar::header_room::indicator_room;
use crate::sidebar::header_room::{
    centred_indicator_room, centred_leading, corner_claim, corner_over_peek,
};
pub use downloads_button::downloads_button;
pub use press_to_drag::PressToDrag;

pub const INDICATOR_X: f32 = 84.0;
pub const INDICATOR_HEIGHT: f32 = ardia_theme::tokens::icon_button::TOOLBAR.box_size;
pub const INDICATOR_PAD: f32 = 9.0;
pub const INDICATOR_ICON_WIDTH: f32 = 32.0;
pub const INDICATOR_ICON_MIN_WIDTH: f32 = 26.0;
pub fn indicator_font() -> f32 {
    crate::primitives::tokens::type_size::body()
}
pub const HEADER_RIGHT: f32 = 8.0;
pub const PROFILE_BUTTON_ANCHOR: &str = "profile-button";
pub const DOWNLOADS_SIZE: f32 = ardia_theme::tokens::icon_button::TOOLBAR.box_size;
pub const DOWNLOADS_GLYPH: f32 = ardia_theme::tokens::icon_button::TOOLBAR.glyph;
pub const DOWNLOADS_GAP: f32 = ardia_theme::layout::toolbar::BUTTON_GAP;
pub const FOOTER_BAND_BOTTOM: f32 = 3.0;
pub const TOOLS_PITCH: f32 = ardia_theme::layout::toolbar::BUTTON_PITCH;
pub const TOOLS_PLATE: f32 = ardia_theme::tokens::icon_button::TOOLBAR.box_size;
pub const TOOLS_BUTTON: f32 = ardia_theme::tokens::icon_button::TOOLBAR.box_size;
const TOOLS_MIN_PLATE: f32 = 28.0;
const TOOLS_NAV_GAP: f32 = 0.5;
const TOOLS_TOGGLE_GAP: f32 = 1.0;
pub const TOOLS_GLYPH: f32 = ardia_theme::tokens::icon_button::TOOLBAR.glyph;
pub const TOOLS_EDGE: f32 = sidebar::INSET + 1.0;
pub const TOOLS_TOGGLE_X: f32 = 70.75 + 32.0;
pub const NAV_LEFT_WITHOUT_TOGGLE: f32 = 70.75 + 27.0 - TOOLS_PITCH;
pub const FULL_SCREEN_TOGGLE_X: f32 = 29.0;

pub fn toggle_x(window_full_screen: bool) -> f32 {
    if window_full_screen {
        FULL_SCREEN_TOGGLE_X
    } else if crate::window::caption_buttons::platform() == Platform::Mac {
        TOOLS_TOGGLE_X.max(mac_lights_end() + TOOLS_PLATE / 2.0)
    } else {
        TOOLS_TOGGLE_X
    }
}

pub fn footer_downloads_inset() -> f32 {
    FOOTER_BAND_BOTTOM + (sidebar::FOOTER_HEIGHT - FOOTER_BAND_BOTTOM - DOWNLOADS_SIZE) / 2.0
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum IndicatorShape {
    Hidden,
    Name(f32),
    Icon,
}

pub fn indicator_shape(room: f32, text_width: f32, wanted: bool) -> IndicatorShape {
    if !wanted || room < INDICATOR_ICON_MIN_WIDTH {
        return IndicatorShape::Hidden;
    }
    if room < INDICATOR_ICON_WIDTH {
        return IndicatorShape::Icon;
    }
    let name_room = room - 2.0 * INDICATOR_PAD;
    if text_width <= name_room || name_room >= sidebar::PROFILE_NAME_MIN_TRUNCATED {
        IndicatorShape::Name((text_width + 2.0 * INDICATOR_PAD).min(room))
    } else {
        IndicatorShape::Icon
    }
}

pub fn downloads_in_footer(c: &Chrome) -> bool {
    c.layout.sidebar_shows_address() || header_actions_crowded(c)
}

fn header_menu_room(c: &Chrome) -> f32 {
    if header_menu(c) {
        TOOLS_PLATE + DOWNLOADS_GAP
    } else {
        0.0
    }
}

fn header_actions_crowded(c: &Chrome) -> bool {
    let overhang = dia_leading_overhang(c);
    let corner = corner_claim(c);
    if overhang.max(corner) <= 0.0 || c.layout.strip.is_some() {
        return false;
    }
    let update = crate::sidebar::update_button::width(c, crate::sidebar::update_button::Fit::Icon);
    let downloads = if reserve_downloads_space(c) {
        DOWNLOADS_SIZE
    } else {
        0.0
    };
    let gap = if update > 0.0 && downloads > 0.0 {
        crate::sidebar::update_button::GAP
    } else {
        0.0
    };
    INDICATOR_X + overhang + update + gap + downloads + header_menu_room(c) + HEADER_RIGHT + corner
        > c.layout.sidebar_width + 0.01
}

pub fn minimal_parts_hidden(c: &Chrome) -> bool {
    crate::sidebar::row_look::quiet(c)
}

pub fn has_downloads(c: &Chrome) -> bool {
    !minimal_parts_hidden(c)
        && !ardia_theme::theme_look::hides("downloads")
        && !crate::pages::downloads::shown_downloads(c.state, &c.window.id)
            .items
            .is_empty()
}

pub(super) fn reserve_downloads_space(c: &Chrome) -> bool {
    if !crate::sidebar::footer::dots_shown(c) {
        return has_downloads(c);
    }
    !ardia_theme::theme_look::hides("downloads")
        && c.state.downloads.items().iter().any(|d| !d.is_private())
}

fn caption_row(c: &Chrome) -> f32 {
    if c.layout.layout == ardia_state::model::EffectiveLayout::ArcSidebar {
        (c.layout.header - sidebar::HEADER).max(0.0)
    } else {
        crate::window::layout::caption_row_height(true, c.layout.window_frame)
    }
}

fn arc_row_y(c: &Chrome) -> f32 {
    lights::ARC_CENTER[1] + caption_row(c)
}

fn windows_arc_header(c: &Chrome) -> bool {
    crate::window::caption_buttons::platform() == Platform::Windows
        && c.layout.sidebar_shows_address()
}

fn header_menu(c: &Chrome) -> bool {
    windows_arc_header(c)
        || crate::window::caption_buttons::header_menu(
            c.layout,
            crate::window::caption_buttons::platform(),
            c.layout.window_frame,
        )
}

pub(crate) fn mac_lights_end() -> f32 {
    crate::primitives::theme_bridge::mac_traffic_lights_end(lights::X, 6.0)
}

pub(crate) fn mac_lights_lead() -> f32 {
    use crate::window::caption_buttons::LIGHT;
    (LIGHT / 2.0 + 6.0) / crate::scale::current()
}

fn mac_indicator_overhang() -> f32 {
    (mac_lights_end() - INDICATOR_X).max(0.0)
}

fn dia_leading_overhang(c: &Chrome) -> f32 {
    if crate::window::caption_buttons::platform() == Platform::Mac {
        if c.layout.trailing {
            return 0.0;
        }
        return mac_indicator_overhang();
    }
    if corner_over_peek(c.layout).is_some()
        && strip_slot_empty(Platform::Linux, c.layout.window_frame)
    {
        return sidebar::INSET - INDICATOR_X;
    }
    crate::window::caption_buttons::leading_overhang(
        crate::window::caption_buttons::platform(),
        crate::window::caption_buttons::Spot::DiaSidebar,
        c.layout.window_frame,
    )
}

fn menu_in_caption_row(c: &Chrome) -> bool {
    caption_row(c) > 0.0
}

fn nav_width(c: &Chrome) -> f32 {
    let menu_in_nav = header_menu(c) && !menu_in_caption_row(c);
    c.layout.sidebar_width - if menu_in_nav { TOOLS_PITCH } else { 0.0 }
}

fn header_menu_button(c: &Chrome, center: [f32; 2]) -> Option<AnyElement> {
    header_menu(c).then(|| {
        crate::window::caption_buttons::HeaderMenu {
            docked: c.layout.peek.is_none(),
            emit: c.emit.clone(),
            p: *c.p,
            look: crate::window::caption_buttons::MenuLook {
                icon: if windows_arc_header(c) {
                    Icon::Ellipsis
                } else {
                    Icon::LineThree
                },
                size: TOOLS_PLATE,
                height: TOOLS_PLATE,
                radius: ardia_theme::tokens::radius::toolbar(),
                glyph: TOOLS_GLYPH,
            },
            center,
            origin: [c.layout.sidebar.map_or(0.0, |rect| rect.x), 0.0],
        }
        .into_any_element()
    })
}

fn lights_y(c: &Chrome) -> f32 {
    if c.layout.sidebar_shows_address() {
        arc_row_y(c)
    } else {
        lights::center(c.layout.frame.inset, c.state.settings.compact_toolbar)[1]
    }
}

pub fn move_window_natively(window: &gpui::Window) {
    hand_window_drag_to_system(window, gpui::Window::start_window_move);
}

pub fn move_window_after_drag(window: &gpui::Window) {
    hand_window_drag_to_system(window, gpui::Window::start_held_window_move);
}

pub fn hand_window_drag_to_system(window: &gpui::Window, start: impl FnOnce(&gpui::Window)) {
    if !window.is_fullscreen() {
        ardia_telemetry::counts::count("window_drags_native");
    }
    start(window);
}

pub const EMPTY_BAR: &str = "empty-bar";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TitlebarGesture {
    Drag,
    Zoom,
    Rest,
}

pub fn titlebar_gesture(
    previous: Option<gpui::PressMark>,
    press: gpui::PressMark,
) -> TitlebarGesture {
    let continues = previous.is_some_and(|previous| {
        previous.target == press.target
            && previous.serial.wrapping_add(1) == press.serial
            && previous.clicks + 1 == press.clicks
    });
    match (continues, press.clicks) {
        (true, 2) => TitlebarGesture::Zoom,
        (true, _) => TitlebarGesture::Rest,
        (false, _) => TitlebarGesture::Drag,
    }
}

pub fn note_titlebar_press(
    target: &'static str,
    event: &gpui::MouseDownEvent,
    window: &mut gpui::Window,
) -> TitlebarGesture {
    let previous = window.mark_press(target, event.click_count);
    let press = gpui::PressMark {
        serial: window.mouse_down_serial(),
        clicks: event.click_count,
        target,
    };
    titlebar_gesture(previous, press)
}

pub fn titlebar_press(event: &gpui::MouseDownEvent, window: &mut gpui::Window) {
    match note_titlebar_press(EMPTY_BAR, event, window) {
        TitlebarGesture::Zoom => window.titlebar_double_click(),
        TitlebarGesture::Drag => move_window_natively(window),
        TitlebarGesture::Rest => {}
    }
}

pub fn window_drag(this: gpui::Div) -> gpui::Div {
    this.on_mouse_down(MouseButton::Left, |event, window, _| {
        titlebar_press(event, window)
    })
}

pub fn frame_window_drag(this: gpui::Div) -> gpui::Div {
    this.on_mouse_down(MouseButton::Left, |_, window, _| {
        move_window_natively(window)
    })
}

pub fn frame_drag_strips(
    strips: Vec<crate::window::layout::FrameDragStrip>,
) -> Vec<gpui::AnyElement> {
    strips
        .into_iter()
        .map(|strip| {
            let id = strip.id;
            frame_window_drag(div())
                .id(id)
                .debug_selector(move || id.into())
                .absolute()
                .left(px(strip.rect.x))
                .top(px(strip.rect.y))
                .w(px(strip.rect.w))
                .h(px(strip.rect.h))
                .into_any_element()
        })
        .collect()
}

struct ByFit {
    text: SharedString,
    room: f32,
    wanted: bool,
    name: Option<AnyElement>,
    glyph: Option<AnyElement>,
}

impl Element for ByFit {
    type RequestLayoutState = Option<AnyElement>;
    type PrepaintState = ();

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let mut font = window.text_style().font();
        font.weight = FontWeight::SEMIBOLD;
        let run = TextRun {
            len: self.text.len(),
            font,
            color: hsla(SHADE),
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let measured = window
            .text_system()
            .shape_line(
                self.text.clone(),
                px(indicator_font()),
                std::slice::from_ref(&run),
                None,
            )
            .width;
        let width = crate::scale::points(measured).ceil();
        let mut chosen = match indicator_shape(self.room, width, self.wanted) {
            IndicatorShape::Hidden => None,
            IndicatorShape::Name(_) => self.name.take(),
            IndicatorShape::Icon => self.glyph.take(),
        };
        match chosen.as_mut() {
            Some(element) => (element.request_layout(window, cx), chosen),
            None => (window.request_layout(gpui::Style::default(), [], cx), None),
        }
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: gpui::Bounds<Pixels>,
        chosen: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        if let Some(element) = chosen.as_mut() {
            element.prepaint(window, cx);
        }
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: gpui::Bounds<Pixels>,
        chosen: &mut Self::RequestLayoutState,
        _prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        if let Some(element) = chosen.as_mut() {
            element.paint(window, cx);
        }
    }
}

fn indicator_plate(c: &Chrome, id: &'static str, incognito: bool) -> gpui::Stateful<gpui::Div> {
    if incognito {
        return div()
            .id(id)
            .flex_none()
            .h(px(INDICATOR_HEIGHT))
            .flex()
            .items_center()
            .justify_center()
            .a11y(crate::primitives::a11y::Role::Group, "Incognito")
            .tooltip(tooltip("Incognito".into(), c.p))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Middle, |_, _, cx| cx.stop_propagation());
    }
    let emit = c.emit.clone();
    let tip = "Switch between profiles";
    IconButton::toolbar_surface(
        id,
        tip,
        INDICATOR_HEIGHT,
        ardia_theme::tokens::radius::toolbar(),
        false,
        c.p,
    )
    .w(gpui::auto())
    .child(drawn_anchor::probe(
        &c.window.id,
        PROFILE_BUTTON_ANCHOR,
        false,
    ))
    .tooltip(tooltip(tip.into(), c.p))
    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
    .on_mouse_down(MouseButton::Right, {
        let emit = c.emit.clone();
        let profile = c.window.profile_id.clone();
        move |event, window, cx| {
            cx.stop_propagation();
            emit.send(
                Msg::Menu(Some((
                    MenuTarget::ProfileItem(profile.clone()),
                    event.position,
                ))),
                window,
                cx,
            );
        }
    })
    .on_click(move |event, window, cx| {
        emit.send(
            Msg::Menu(Some((MenuTarget::Profile, event.position()))),
            window,
            cx,
        );
    })
}

pub fn indicator_wanted(c: &Chrome) -> bool {
    matches!(
        crate::content::toolbar::incognito_cue_placement(c),
        crate::content::toolbar::IncognitoCuePlacement::SidebarHeader
            | crate::content::toolbar::IncognitoCuePlacement::TabStrip
    ) || (c.window.kind != WindowKind::Incognito && c.state.profile_order.len() >= 2)
}

pub fn profile_indicator(c: &Chrome, room: f32) -> AnyElement {
    let p = *c.p;
    let incognito = c.window.kind == WindowKind::Incognito;
    let wanted = indicator_wanted(c);
    let name = if incognito {
        SharedString::new_static("Incognito")
    } else {
        SharedString::from(
            c.state
                .profile(c.window.profile_id.as_str())
                .map_or_else(String::new, |profile| profile.name.clone()),
        )
    };
    let color = if incognito { p.text } else { p.profile_name };
    let named = indicator_plate(c, "profile-indicator", incognito)
        .debug_selector(|| "profile-indicator".into())
        .max_w(px(room.max(0.0)))
        .px(px(INDICATOR_PAD))
        .child(
            div()
                .min_w_0()
                .truncate()
                .text_size(px(indicator_font()))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(color)
                .child(name.clone()),
        )
        .into_any_element();
    let glyph = indicator_plate(c, "profile-indicator-icon", incognito)
        .debug_selector(|| "profile-indicator-icon".into())
        .w(px(INDICATOR_ICON_WIDTH.min(room)))
        .child(icon(
            if incognito {
                Icon::Incognito
            } else {
                Icon::Person
            },
            14.,
            color,
        ))
        .into_any_element();
    ByFit {
        text: name,
        room,
        wanted,
        name: Some(named),
        glyph: Some(glyph),
    }
    .into_any_element()
}

fn toggle_downloads_panel(
    emit: &crate::msg::Emit,
    window_id: &ardia_state::WindowId,
    open: bool,
    pressed: bool,
    window: &mut Window,
    cx: &mut App,
) {
    if pressed && crate::popovers::downloads::click_closed_panel(window_id) {
        ardia_telemetry::counts::count("downloads_panel_closes_button");
        return;
    }
    ardia_telemetry::counts::count(if open {
        "downloads_panel_closes_button"
    } else {
        "downloads_panel_opens_button"
    });
    emit.send(Msg::command("downloads"), window, cx);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HeaderButton {
    Back,
    Forward,
    Reload,
}

fn nav_left_bound(toggle: bool, window_full_screen: bool) -> f32 {
    match (toggle, window_full_screen) {
        (true, _) => toggle_x(window_full_screen),
        (false, true) => FULL_SCREEN_TOGGLE_X - TOOLS_PITCH,
        (false, false) if crate::window::caption_buttons::platform() == Platform::Mac => {
            NAV_LEFT_WITHOUT_TOGGLE + mac_indicator_overhang()
        }
        (false, false) => NAV_LEFT_WITHOUT_TOGGLE,
    }
}

fn nav_buttons_for_count(count: usize) -> Vec<HeaderButton> {
    match count {
        0 => Vec::new(),
        1 => vec![HeaderButton::Reload],
        2 => vec![HeaderButton::Back, HeaderButton::Reload],
        _ => vec![
            HeaderButton::Back,
            HeaderButton::Forward,
            HeaderButton::Reload,
        ],
    }
}

pub fn nav_buttons_fitting(
    width: f32,
    toggle: bool,
    window_full_screen: bool,
) -> (Vec<HeaderButton>, f32) {
    let span = width - TOOLS_EDGE - TOOLS_BUTTON / 2.0 - nav_left_bound(toggle, window_full_screen);
    let count = (span / TOOLS_BUTTON).floor().clamp(0.0, 3.0) as usize;
    let step = if count > 0 {
        TOOLS_PITCH.min(span / count as f32)
    } else {
        TOOLS_PITCH
    };
    (nav_buttons_for_count(count), step)
}

fn shows_arc_toggle(c: &Chrome) -> bool {
    c.state.settings.show_sidebar_button
        && !minimal_parts_hidden(c)
        && !ardia_theme::theme_look::hides("sidebarButton")
}

fn arc_lights_hidden(c: &Chrome) -> bool {
    use crate::window::caption_buttons::{Spot, placement, platform};
    let platform = platform();
    if platform == Platform::Mac {
        return c.layout.window_frame.full_screen;
    }
    if platform == Platform::Linux {
        let placed = placement(platform, Spot::of(c.layout), false, c.layout.window_frame);
        return placed.caption_row || placed.spot.is_empty();
    }
    c.layout.window_frame.full_screen && !crate::sidebar::app_menu::shown_on(platform)
}

pub fn nav_plate(step: f32, first_from_toggle: Option<f32>) -> f32 {
    let plate = TOOLS_PLATE.min(step);
    first_from_toggle.map_or(plate, |distance| plate.min(2.0 * distance - TOOLS_PLATE))
}

fn nav_last_center(width: f32) -> f32 {
    width - TOOLS_EDGE - TOOLS_BUTTON / 2.0
}

struct ArcNav {
    toggle: bool,
    at: f32,
    buttons: Vec<HeaderButton>,
    step: f32,
    plate: f32,
    first_nav: f32,
    menu_x: f32,
    indicator: Option<(f32, f32)>,
}

fn arc_incognito_left(toggle: bool, at: f32, native: bool) -> f32 {
    if toggle {
        (at + TOOLS_PLATE / 2.0 + 6.0).max(INDICATOR_X)
    } else if native {
        INDICATOR_X + mac_indicator_overhang()
    } else {
        INDICATOR_X
    }
}

fn nav_buttons_fitting_from(width: f32, left_bound: f32) -> (Vec<HeaderButton>, f32, f32) {
    let reach = (nav_last_center(width) - left_bound).max(0.0);
    let (count, step) = if reach >= 2.5 * TOOLS_MIN_PLATE + 2.0 * TOOLS_NAV_GAP {
        (3, TOOLS_PITCH.min((reach + 0.5 * TOOLS_NAV_GAP) / 2.5))
    } else if reach >= 1.5 * TOOLS_MIN_PLATE + TOOLS_NAV_GAP {
        (2, TOOLS_PITCH.min((reach + 0.5 * TOOLS_NAV_GAP) / 1.5))
    } else if reach >= 0.5 * TOOLS_MIN_PLATE {
        (1, TOOLS_PITCH)
    } else {
        (0, TOOLS_PITCH)
    };
    let plate = if count == 0 {
        TOOLS_PLATE
    } else {
        let first = nav_last_center(width) - (count - 1) as f32 * step;
        let plate = TOOLS_PLATE.min(2.0 * (first - left_bound));
        if count > 1 {
            plate.min((step - 1.0).max(TOOLS_MIN_PLATE))
        } else {
            plate
        }
    };
    (nav_buttons_for_count(count), step, plate)
}

fn arc_nav_layout(c: &Chrome, show_incognito: bool) -> ArcNav {
    if windows_arc_header(c) {
        return windows_arc_nav_layout(c, show_incognito);
    }
    let width = nav_width(c);
    let toggle = shows_arc_toggle(c);
    let clear = arc_lights_hidden(c);
    let native = !clear && crate::window::caption_buttons::platform() == Platform::Mac;
    let at = toggle_x(clear);
    let indicator_left = arc_incognito_left(toggle, at, native);
    let (buttons, step, plate) = if show_incognito {
        nav_buttons_fitting_from(width, indicator_left + INDICATOR_ICON_WIDTH + 6.0)
    } else if native {
        let left = if toggle {
            at + TOOLS_PLATE / 2.0 + TOOLS_TOGGLE_GAP
        } else {
            mac_lights_end()
        };
        nav_buttons_fitting_from(width, left)
    } else {
        let (buttons, step) = nav_buttons_fitting(width, toggle, clear);
        let first_from_toggle = (toggle && !buttons.is_empty())
            .then(|| nav_last_center(width) - (buttons.len() - 1) as f32 * step - at);
        let plate = nav_plate(step, first_from_toggle);
        (buttons, step, plate)
    };
    let last = nav_last_center(width);
    let first_nav = if buttons.is_empty() {
        last
    } else {
        last - (buttons.len() - 1) as f32 * step
    };
    let mut nav = ArcNav {
        toggle,
        at,
        plate,
        buttons,
        step,
        first_nav,
        menu_x: nav_last_center(c.layout.sidebar_width),
        indicator: None,
    };
    if show_incognito {
        let has_nav = has_arc_nav(c, &nav.buttons);
        let left = indicator_left;
        let right_bound = if has_nav {
            nav.first_nav - nav.plate / 2.0 - 6.0
        } else {
            nav_width(c) - HEADER_RIGHT
        };
        nav.indicator = Some((left, (right_bound - left).max(0.0)));
    }
    nav
}

fn has_arc_nav(c: &Chrome, buttons: &[HeaderButton]) -> bool {
    c.active.is_some()
        && !minimal_parts_hidden(c)
        && !ardia_theme::theme_look::hides("navButtons")
        && !buttons.is_empty()
}

fn windows_arc_nav_layout(c: &Chrome, show_incognito: bool) -> ArcNav {
    let width = c.layout.sidebar_width;
    let toggle = shows_arc_toggle(c);
    let menu_x = TOOLS_EDGE + TOOLS_PLATE / 2.0;
    let mut edge = TOOLS_EDGE + TOOLS_PLATE;
    let at = if toggle {
        let center = edge + (TOOLS_PITCH - TOOLS_PLATE) + TOOLS_PLATE / 2.0;
        edge += TOOLS_PITCH;
        center
    } else {
        menu_x
    };
    let indicator = show_incognito.then_some((edge + 6.0, TOOLS_PLATE));
    let first_nav = match indicator {
        Some((left, reserve)) => left + reserve + 6.0 + TOOLS_PLATE / 2.0,
        None => edge + (TOOLS_PITCH - TOOLS_PLATE) + TOOLS_PLATE / 2.0,
    };
    let nav_left = first_nav - TOOLS_PLATE / 2.0;
    let gap = TOOLS_PITCH - TOOLS_PLATE;
    let room = (width - TOOLS_EDGE - nav_left).max(0.0);
    let count = if room + 0.001 >= 3.0 * TOOLS_PLATE + 2.0 * gap {
        3
    } else if room + 0.001 >= 2.0 * TOOLS_PLATE + gap {
        2
    } else if room + 0.001 >= TOOLS_PLATE {
        1
    } else {
        0
    };
    let buttons = nav_buttons_for_count(count);
    let has_nav = has_arc_nav(c, &buttons);
    let indicator = indicator.map(|(left, reserve)| {
        let room = if has_nav {
            reserve
        } else {
            (width - HEADER_RIGHT - left).max(0.0)
        };
        (left, room)
    });
    ArcNav {
        toggle,
        at,
        buttons,
        step: TOOLS_PITCH,
        plate: TOOLS_PLATE,
        first_nav,
        menu_x,
        indicator,
    }
}

fn header_tools(c: &Chrome, nav: ArcNav) -> Vec<AnyElement> {
    let p = c.p;
    let minimal = minimal_parts_hidden(c);
    let ArcNav {
        toggle,
        at,
        buttons,
        step,
        plate,
        first_nav,
        menu_x,
        ..
    } = nav;
    let right = c.layout.trailing;
    let y = arc_row_y(c);
    let place = |center, plate| NavPlace {
        left: center - plate / 2.0,
        top: y - plate / 2.0,
        button: plate,
        radius: ardia_theme::tokens::radius::toolbar(),
        glyph: TOOLS_GLYPH,
    };
    let menu_y = if menu_in_caption_row(c) {
        lights::ARC_CENTER[1]
    } else {
        y
    };
    let mut out: Vec<AnyElement> = header_menu_button(c, [menu_x, menu_y])
        .into_iter()
        .collect();
    if toggle {
        let toggle_place = place(at, TOOLS_PLATE);
        out.push(
            div()
                .debug_selector(|| "arc-sidebar-toggle".into())
                .when(c.layout.peek.is_none(), |this| {
                    this.on_mouse_down(MouseButton::Right, window_menu::control_press)
                })
                .absolute()
                .left(px(toggle_place.left))
                .top(px(toggle_place.top))
                .child(
                    IconButton::new(
                        "arc-sidebar-toggle",
                        if right {
                            Icon::SidebarRight
                        } else {
                            Icon::SidebarLeft
                        },
                        p,
                    )
                    .size(ardia_theme::tokens::icon_button::TOOLBAR)
                    .observed_control(crate::press_telemetry::dead_click::SIDEBAR_TOGGLE)
                    .tooltip(
                        with_shortcut("Hide Tabs", hint(c.state, "toggleSidebar")),
                        p,
                    )
                    .on_click(c.emit.click(Msg::command("toggleSidebar"))),
                )
                .into_any_element(),
        );
    }
    let Some(tab) = c
        .active
        .filter(|_| !minimal && !ardia_theme::theme_look::hides("navButtons"))
    else {
        return out;
    };
    let history = history_of(c.state, tab, c.host.as_ref());
    let back = back_msgs(c.state, tab, c.host.back_to_new_tab(&tab.id));
    let ink = crate::content::toolbar::ink_for(c, None);
    for (index, button) in buttons.into_iter().enumerate() {
        let place = place(first_nav + index as f32 * step, plate);
        let element = match button {
            HeaderButton::Back | HeaderButton::Forward => {
                let (id, direction, command) = if button == HeaderButton::Back {
                    ("arc-back", HistoryDirection::Back, "back")
                } else {
                    ("arc-forward", HistoryDirection::Forward, "forward")
                };
                HistoryButton {
                    id,
                    direction,
                    tab: Arc::clone(tab),
                    history,
                    place,
                    ink,
                    hint: hint(c.state, command),
                    p: *p,
                    emit: c.emit.clone(),
                    host: Arc::clone(c.host),
                    back: back.clone(),
                    focus: None,
                }
                .into_any_element()
            }
            HeaderButton::Reload => ReloadButton {
                id: "arc-reload",
                tab: Some(Arc::clone(tab)),
                loading: tab.live.loading,
                place,
                ink,
                hint: hint(c.state, "reload"),
                p: *p,
                emit: c.emit.clone(),
                window: c.window.id.clone(),
                focus: None,
            }
            .into_any_element(),
        };
        out.push(element);
    }
    out
}

pub fn header(c: &Chrome) -> AnyElement {
    let arc = c.layout.sidebar_shows_address();
    let downloads_here = has_downloads(c) && !downloads_in_footer(c);
    let base = window_drag(div())
        .id("sidebar-header")
        .debug_selector(|| "sidebar-header".into())
        .on_drag_move(crate::sidebar::drag::link_left_rows(c))
        .flex_none()
        .relative()
        .mx(px(-sidebar::INSET))
        .h(px(c.layout.header))
        .on_mouse_down(MouseButton::Right, {
            let emit = c.emit.clone();
            let docked = c.layout.peek.is_none();
            move |event, window, cx| {
                if docked && window_menu::show(event, window, cx) {
                    return;
                }
                emit.send(
                    Msg::Menu(Some((MenuTarget::NewTab, event.position))),
                    window,
                    cx,
                )
            }
        });
    if c.layout.header <= sidebar::INSET {
        return base.into_any_element();
    }
    if arc {
        let show_incognito = crate::content::toolbar::incognito_cue_placement(c)
            == crate::content::toolbar::IncognitoCuePlacement::SidebarHeader;
        let nav = arc_nav_layout(c, show_incognito);
        let indicator = nav.indicator;
        return base
            .children(header_tools(c, nav))
            .when_some(indicator, |this, (left, room)| {
                this.child(
                    div()
                        .absolute()
                        .left(px(left))
                        .top(px(arc_row_y(c) - INDICATOR_HEIGHT / 2.0))
                        .child(profile_indicator(c, room)),
                )
            })
            .into_any_element();
    }
    let profile_shown = !ardia_theme::theme_look::hides("profile");
    let centred = c.layout.window_frame.full_screen || c.layout.lights_in_toolbar();
    let sides = if centred { 2.0 } else { 1.0 };
    let menu_room = header_menu_room(c);
    let actions_here = !downloads_in_footer(c);
    let update_slot = |fit| {
        if actions_here {
            crate::sidebar::update_button::slot(c, fit)
        } else {
            0.0
        }
    };
    let overhang = if centred {
        0.0
    } else {
        dia_leading_overhang(c)
    };
    let [corner_room, row_y] = corner_over_peek(c.layout).unwrap_or_else(|| [0.0, lights_y(c)]);
    let buttons_room = if centred {
        centred_indicator_room(c.layout.sidebar_width, downloads_here)
    } else {
        indicator_room(c.layout.sidebar_width, downloads_here)
    } - menu_room
        - overhang
        - corner_room;
    let fit = crate::sidebar::update_button::fit_for(
        buttons_room,
        sides * update_slot(crate::sidebar::update_button::Fit::Label),
        if profile_shown && indicator_wanted(c) {
            INDICATOR_ICON_WIDTH
        } else {
            0.0
        },
    );
    let update = actions_here
        .then(|| crate::sidebar::update_button::update_button(c, fit))
        .flatten();
    let room = buttons_room - sides * update_slot(fit);
    let leading = if centred {
        centred_leading(
            if actions_here {
                crate::sidebar::update_button::width(c, fit)
            } else {
                0.0
            },
            downloads_here,
        )
    } else {
        INDICATOR_X + overhang
    };
    let downloads =
        crate::sidebar::header_room::header_downloads(c, downloads_here, update.is_some());
    base.pl(px(leading))
        .pr(px(HEADER_RIGHT + corner_room))
        .pt(px(row_y - INDICATOR_HEIGHT / 2.0))
        .flex()
        .items_start()
        .when(centred, |this| this.child(div().flex_1()))
        .when(profile_shown, |this| this.child(profile_indicator(c, room)))
        .child(div().flex_1())
        .when_some(update, |this, update| {
            this.child(
                div()
                    .when(c.layout.peek.is_none(), |this| {
                        this.on_mouse_down(MouseButton::Right, window_menu::control_press)
                    })
                    .flex_none()
                    .h(px(DOWNLOADS_SIZE))
                    .flex()
                    .items_center()
                    .child(update),
            )
        })
        .children(downloads.into_iter().flatten())
        .when(header_menu(c), |this| {
            this.child(
                div()
                    .flex_none()
                    .relative()
                    .ml(px(DOWNLOADS_GAP))
                    .w(px(TOOLS_PLATE))
                    .h(px(DOWNLOADS_SIZE))
                    .children(header_menu_button(
                        c,
                        [TOOLS_PLATE / 2.0, DOWNLOADS_SIZE / 2.0],
                    )),
            )
        })
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_indicator_shows_the_whole_name_when_it_fits() {
        assert_eq!(
            indicator_shape(120.0, 60.0, true),
            IndicatorShape::Name(78.0)
        );
    }

    #[test]
    fn the_indicator_cuts_a_name_only_when_52_points_of_it_fit() {
        assert_eq!(
            indicator_shape(70.0, 200.0, true),
            IndicatorShape::Name(70.0)
        );
        assert_eq!(indicator_shape(69.0, 200.0, true), IndicatorShape::Icon);
        assert_eq!(
            indicator_shape(40.0, 20.0, true),
            IndicatorShape::Name(38.0)
        );
    }

    #[test]
    fn the_indicator_hides_without_room_or_a_second_profile() {
        assert_eq!(indicator_shape(25.0, 10.0, true), IndicatorShape::Hidden);
        assert_eq!(indicator_shape(300.0, 10.0, false), IndicatorShape::Hidden);
    }

    #[test]
    fn the_icon_narrows_to_fit_before_the_indicator_hides() {
        assert_eq!(indicator_shape(31.0, 10.0, true), IndicatorShape::Icon);
        assert_eq!(indicator_shape(26.0, 60.0, true), IndicatorShape::Icon);
    }

    #[test]
    fn the_incognito_icon_fits_beside_the_sidebar_button_in_the_narrowest_sidebar() {
        let width = ardia_theme::layout::SIDEBAR_MIN_WIDTH;
        let left = arc_incognito_left(true, TOOLS_TOGGLE_X, true);
        let (buttons, _, _) = nav_buttons_fitting_from(width, left + INDICATOR_ICON_WIDTH + 6.0);
        assert!(buttons.is_empty());
        let room = width - HEADER_RIGHT - left;
        assert_eq!(indicator_shape(room, 60.0, true), IndicatorShape::Icon);
    }

    #[test]
    fn footer_downloads_sit_centred_on_the_band() {
        assert_eq!(footer_downloads_inset(), 7.0);
    }

    #[test]
    fn header_tools_fit_three_buttons_in_a_wide_sidebar() {
        let (buttons, step) = nav_buttons_fitting(240.0, true, false);
        assert_eq!(
            buttons,
            vec![
                HeaderButton::Back,
                HeaderButton::Forward,
                HeaderButton::Reload
            ]
        );
        assert_eq!(step, TOOLS_PITCH);
        let (default_width, _) = nav_buttons_fitting(190.0, true, false);
        assert_eq!(
            default_width,
            vec![HeaderButton::Back, HeaderButton::Reload]
        );
        let (narrow, _) = nav_buttons_fitting(160.0, true, false);
        assert_eq!(narrow, vec![HeaderButton::Reload]);
        let (without_toggle, _) = nav_buttons_fitting(160.0, false, false);
        assert_eq!(
            without_toggle,
            vec![HeaderButton::Back, HeaderButton::Reload]
        );
    }

    #[test]
    fn incognito_header_keeps_reload_before_back_and_forward() {
        let left = arc_incognito_left(true, TOOLS_TOGGLE_X, true) + INDICATOR_ICON_WIDTH + 6.0;
        let (one, _, _) = nav_buttons_fitting_from(left + TOOLS_EDGE + TOOLS_PLATE, left);
        assert_eq!(one, vec![HeaderButton::Reload]);
        let (two, _, _) = nav_buttons_fitting_from(left + TOOLS_EDGE + 2.0 * TOOLS_PLATE, left);
        assert_eq!(two, vec![HeaderButton::Back, HeaderButton::Reload]);
        let (three, _, _) = nav_buttons_fitting_from(left + TOOLS_EDGE + 3.0 * TOOLS_PLATE, left);
        assert_eq!(
            three,
            vec![
                HeaderButton::Back,
                HeaderButton::Forward,
                HeaderButton::Reload
            ]
        );
    }

    #[test]
    fn a_hidden_sidebar_button_leaves_reload_its_room() {
        let (buttons, _) = nav_buttons_fitting(180.0, false, false);
        assert_eq!(
            buttons,
            vec![
                HeaderButton::Back,
                HeaderButton::Forward,
                HeaderButton::Reload
            ]
        );
        let (full_screen, _) = nav_buttons_fitting(120.0, false, true);
        assert_eq!(full_screen.len(), 3);
    }

    #[test]
    fn the_sidebar_button_keeps_its_plate_and_back_stays_clear_of_it() {
        for width in (150..=320).map(|w| w as f32) {
            let (buttons, step) = nav_buttons_fitting(width, true, false);
            if buttons.is_empty() {
                continue;
            }
            let back = nav_last_center(width) - (buttons.len() - 1) as f32 * step;
            let plate = nav_plate(step, Some(back - TOOLS_TOGGLE_X));
            assert!(
                back - plate / 2.0 >= TOOLS_TOGGLE_X + TOOLS_PLATE / 2.0 - 0.001,
                "back plate overlaps the sidebar button at {width}pt"
            );
            assert!(plate <= step, "nav plates overlap at {width}pt");
        }
        let (_, step) = nav_buttons_fitting(190.0, true, false);
        let back = nav_last_center(190.0) - step;
        assert_eq!(nav_plate(step, Some(back - TOOLS_TOGGLE_X)), TOOLS_PLATE);
    }

    #[test]
    fn the_sidebar_toggle_moves_into_the_lights_gap_in_full_screen() {
        assert_eq!(toggle_x(false), 102.75);
        assert_eq!(toggle_x(true), 29.0);
        let (full, _) = nav_buttons_fitting(160.0, true, true);
        assert_eq!(full.len(), 3);
    }

    #[gpui::test]
    fn header_controls_clear_the_green_light_in_window_points(cx: &mut gpui::TestAppContext) {
        use crate::primitives::theme_bridge::traffic_light_origin;
        use crate::window::layout::{LayoutInput, chrome_layout};
        use ardia_state::model::EffectiveLayout::{ArcSidebar, Sidebar};

        for platform in [Platform::Mac, Platform::Linux, Platform::Windows] {
            let _platform = crate::tests::support::DrawnPlatform::on(cx, platform);
            crate::scale::for_each_test_scale(|scale| {
                assert_eq!(toggle_x(true), 29.0);
                if platform != Platform::Mac {
                    assert_eq!(toggle_x(false), 102.75);
                    assert_eq!(nav_left_bound(false, false), 63.75);
                    assert_eq!(arc_incognito_left(false, toggle_x(false), false), 84.0);
                    return;
                }
                let overhang = mac_indicator_overhang();
                assert_eq!(nav_left_bound(false, false), 63.75 + overhang);
                let indicator = arc_incognito_left(false, toggle_x(false), true);
                assert_eq!(indicator, 84.0 + overhang);
                let room = indicator_room(236.0, false) - overhang;
                assert!((indicator + room - 228.0).abs() < 0.001);
                for (layout, trailing, dock) in [
                    (ArcSidebar, false, 1.0),
                    (ArcSidebar, true, 1.0),
                    (ArcSidebar, false, 0.0),
                    (ArcSidebar, true, 0.0),
                    (Sidebar, false, 1.0),
                    (Sidebar, false, 0.0),
                    (Sidebar, true, 1.0),
                ] {
                    let chrome = chrome_layout(LayoutInput {
                        trailing,
                        dock,
                        peek: 1.0 - dock,
                        ..LayoutInput::for_tests(layout)
                    });
                    let panel = chrome.shown_sidebar().unwrap();
                    let (x, y) = if layout == Sidebar && trailing {
                        (0.0, 0.0)
                    } else {
                        (panel.x, panel.y)
                    };
                    let origin = traffic_light_origin(chrome.lights.unwrap());
                    let green = f32::from(origin.x) + 60.0;
                    let center_y = if layout == ArcSidebar { 24.0 } else { 30.0 };
                    assert_eq!(f32::from(origin.y), (y + center_y) * scale - 7.0);
                    assert_eq!(f32::from(origin.x), (x + 25.0) * scale - 7.0);
                    let gap = |left| f32::from(px(x + left)) - green;
                    assert!((gap(mac_lights_end()) - 6.0).abs() < 0.001);
                    if layout == ArcSidebar {
                        let expected = (62.75 * scale - 53.0).max(6.0);
                        let toggle = toggle_x(false) - TOOLS_PLATE / 2.0;
                        assert!((gap(toggle) - expected).abs() < 0.001);
                    } else if trailing {
                        let toolbar = chrome.card.x + chrome.toolbar_lights_inset();
                        assert!((gap(toolbar) - 6.0).abs() < 0.001);
                    } else {
                        let expected = (59.0 * scale - 53.0).max(6.0);
                        assert!((gap(INDICATOR_X + overhang) - expected).abs() < 0.001);
                    }
                }
            });
        }
    }

    #[gpui::test]
    fn mac_single_row_nav_fits_without_overlapping_lights_or_toggle(cx: &mut gpui::TestAppContext) {
        let _mac = crate::tests::support::DrawnPlatform::on(cx, Platform::Mac);
        crate::scale::for_each_test_scale(|scale| {
            let lights_end = mac_lights_end();
            let toggle_center = toggle_x(false);
            for toggle in [false, true] {
                let left_bound = if toggle {
                    toggle_center + TOOLS_PLATE / 2.0 + TOOLS_TOGGLE_GAP
                } else {
                    lights_end
                };
                for width in (160..=400).map(|w| w as f32) {
                    let (buttons, step, plate) = nav_buttons_fitting_from(width, left_bound);
                    if buttons.is_empty() {
                        continue;
                    }
                    let last = nav_last_center(width);
                    let first = last - (buttons.len() - 1) as f32 * step;
                    assert!(
                        plate >= TOOLS_MIN_PLATE - 0.001 && plate <= step + 0.001,
                        "bad plate {plate} (step {step}) at {width}pt scale {scale} toggle={toggle}"
                    );
                    assert!(
                        first - plate / 2.0 >= left_bound - 0.001,
                        "left overlap at {width}pt scale {scale} toggle={toggle}"
                    );
                    assert!(
                        last + plate / 2.0 <= width - sidebar::INSET + 0.001,
                        "right overflow at {width}pt scale {scale} toggle={toggle}"
                    );
                }
                if (scale - 1.0).abs() < 0.001 {
                    let (at_default, _, _) = nav_buttons_fitting_from(220.0, left_bound);
                    assert_eq!(
                        at_default,
                        vec![
                            HeaderButton::Back,
                            HeaderButton::Forward,
                            HeaderButton::Reload
                        ],
                        "all three nav buttons fit at 220pt scale 1.0 toggle={toggle}"
                    );
                }
            }
        });
    }
}
