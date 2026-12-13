use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use crate::scale::px;
use crate::sidebar::motion_clock;
use ardia_state::actions::{Action, GroupPatch};
use ardia_state::settings::ContainerIndicator;
use ardia_state::tabs::Tab;
use ardia_state::{GroupId, TabId, WindowId};
use gpui::{
    AnyElement, FontWeight, Hsla, IntoElement, MouseButton, ParentElement, ScrollHandle,
    SharedString, Styled, TextRun, canvas, div, linear_color_stop, linear_gradient, point,
    prelude::*,
};

use crate::msg::{MenuTarget, Msg};
use crate::primitives::controls::{IconButton, tooltip};
use crate::primitives::fade_label::fade_label;
use crate::primitives::favicon::{Favicon, render_favicon};
use crate::primitives::glass::{GlassState, control_glass};
use crate::primitives::glass_states::{
    GLASS_CONTROL_GROUP, GlassBacking, GlassStates, stateful_glass,
};
use crate::primitives::icons::{Icon, icon};
use crate::primitives::theme_bridge::hsla;
use crate::sidebar::row_look;
use crate::sidebar::strip_layout::*;
use crate::sidebar::tab_row::{drag_payload, row_id};
use crate::window::chrome::{Chrome, TabDrag, TabDragGhost, tab_title};
use crate::window::layout::Rect;

pub fn strip_minimum(selected: bool, has_favicon: bool) -> f32 {
    use ardia_theme::layout::tab_strip;
    if selected {
        tab_strip::TAB_MIN_SELECTED
    } else if has_favicon {
        tab_strip::TAB_MIN_WITH_FAVICON
    } else {
        tab_strip::TAB_MIN_SHARED_FAVICON
    }
}

#[derive(Clone, Debug, PartialEq)]
struct Revealed {
    tab: TabId,
    span: (f32, f32),
    viewport: f32,
    shown: bool,
    keep_until: Option<std::time::Instant>,
}

const KEEP_REVEALING: std::time::Duration = std::time::Duration::from_millis(400);

type ScrollMemo = (ScrollHandle, Option<Revealed>);

thread_local! {
    static MEASURED: RefCell<HashMap<(String, u32), f32>> = RefCell::new(HashMap::new());
    static SCROLLS: RefCell<HashMap<WindowId, ScrollMemo>> = RefCell::new(HashMap::new());
}

fn measured(text: &str, size: f32) -> Option<f32> {
    MEASURED.with(|m| m.borrow().get(&(text.to_owned(), size.to_bits())).copied())
}

fn measure_probe(texts: Vec<(String, f32)>) -> AnyElement {
    let missing: Vec<(String, f32)> = texts
        .into_iter()
        .filter(|(t, s)| measured(t, *s).is_none())
        .collect();
    if missing.is_empty() {
        return div().into_any_element();
    }
    canvas(
        move |_, window, _| {
            let mut font = window.text_style().font();
            font.weight = FontWeight::SEMIBOLD;
            for (text, size) in &missing {
                let run = TextRun {
                    len: text.len(),
                    font: font.clone(),
                    color: gpui::black(),
                    background_color: None,
                    underline: None,
                    strikethrough: None,
                };
                let width = window
                    .text_system()
                    .shape_line(SharedString::from(text.clone()), px(*size), &[run], None)
                    .width;
                let width = (crate::scale::points(width) * 2.0).ceil() / 2.0;
                MEASURED.with(|m| m.borrow_mut().insert((text.clone(), size.to_bits()), width));
            }
            window.request_animation_frame();
        },
        |_, _, _, _| {},
    )
    .absolute()
    .size_0()
    .into_any_element()
}

fn group_name(c: &Chrome, id: &GroupId) -> String {
    c.state.group(id.as_str()).map_or_else(String::new, |g| {
        if g.name.is_empty() {
            let n = g.tab_ids.len();
            format!("{n} {}", if n == 1 { "Tab" } else { "Tabs" })
        } else {
            g.name.clone()
        }
    })
}

fn group_tint(c: &Chrome, id: &GroupId) -> (Option<Hsla>, bool) {
    let color = c.state.group(id.as_str()).and_then(|g| g.color);
    let bare = matches!(color, Some(ardia_state::groups::GroupColor::NoColor));
    (
        crate::sidebar::group_list::group_tint(color).map(hsla),
        bare,
    )
}

fn folder_chip_width(c: &Chrome, id: &GroupId) -> f32 {
    let label = measured(&group_name(c, id), 12.0)
        .unwrap_or(0.0)
        .min(FOLDER_TITLE_MAX);
    FOLDER_PAD_LEFT + GROUP_ICON + FOLDER_TITLE_GAP + label + 4.0 + 9.0 + FOLDER_PAD_RIGHT
}

fn strip_group_icon(c: &Chrome, id: &GroupId, open: bool, tint: Option<Hsla>) -> AnyElement {
    use crate::sidebar::group_list;
    let group = c.state.group(id.as_str());
    if let Some(own) = group
        .and_then(|g| g.icon.as_deref())
        .filter(|own| group_list::has_own_icon(Some(own)))
    {
        let shown = id.clone();
        let face = match crate::icon_picker::symbols::icon_symbol(Some(own)) {
            Some(name) => div()
                .debug_selector({
                    let shown = shown.clone();
                    let name = name.to_owned();
                    move || format!("strip-group-symbol:{shown}:{name}")
                })
                .flex_none()
                .size(px(GROUP_ICON))
                .flex()
                .items_center()
                .justify_center()
                .child(
                    crate::primitives::icons::symbol_icon(
                        name.to_owned(),
                        Icon::Folder,
                        11.0,
                        tint.unwrap_or(c.p.icon),
                    )
                    .weight(crate::icon_picker::symbols::SymbolWeight::Medium),
                )
                .into_any_element(),
            None => div()
                .debug_selector({
                    let shown = shown.clone();
                    let drawn = matches!(
                        crate::primitives::favicon::favicon_of("", None, Some(own), ""),
                        crate::primitives::favicon::Favicon::Emoji(_)
                    );
                    move || format!("strip-group-emoji:{shown}:{drawn}")
                })
                .child(crate::primitives::favicon::render_favicon(
                    &crate::primitives::favicon::favicon_of("", None, Some(own), ""),
                    GROUP_ICON,
                    c.p,
                ))
                .into_any_element(),
        };
        return div()
            .debug_selector(move || format!("strip-group-icon:{shown}"))
            .child(face)
            .into_any_element();
    }
    let theme = &c.look.theme;
    let palette = group_list::folder_art::cached_palette(
        group_list::group_tint(group.and_then(|g| g.color)),
        c.look.dark,
        theme.power_up_color.unwrap_or(theme.roles.accent),
        c.state.settings.folder_style,
        &theme.window_tint,
    );
    let shown = id.clone();
    div()
        .debug_selector(move || format!("strip-group-folder:{shown}:{open}"))
        .child(group_list::folder_art(
            row_id("strip-group-folder", id.as_str()),
            open,
            GROUP_ICON,
            palette,
        ))
        .into_any_element()
}

fn site_band(c: &Chrome, tab: &Tab) -> Option<Hsla> {
    let ink = crate::content::toolbar::ink_for(c, Some(tab));
    ink.fill.filter(|_| !c.state.settings.minimalism_mode)
}

fn selected_shape(
    c: &Chrome,
    width: f32,
    band: Option<Hsla>,
    container: Option<row_look::ContainerMark>,
) -> AnyElement {
    selected_chip_shape(c.p, width, band, container)
}

pub(crate) fn selected_chip_shape(
    p: &crate::look::Palette,
    width: f32,
    band: Option<Hsla>,
    container: Option<row_look::ContainerMark>,
) -> AnyElement {
    SelectedShape {
        p: *p,
        width,
        band,
        container,
        floating: floating(),
    }
    .into_any_element()
}

pub(crate) fn chip_shell(id: gpui::ElementId, width: f32) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .flex_none()
        .relative()
        .w(px(width))
        .h(px(STRIP_HEIGHT))
}

pub(crate) fn chip_title(title: SharedString, ink: Hsla, width: f32) -> gpui::Div {
    div()
        .flex_1()
        .min_w_0()
        .ml(px(CHIP_LABEL_GAP))
        .child(fade_label(title, ink, 12.).fade_width(title_fade(width)))
}

pub(crate) fn chip_compact(active: bool, width: f32) -> bool {
    !active && width < TITLE_MIN_CHIP
}

fn active_container_wash(c: &Chrome) -> Option<row_look::ContainerMark> {
    let tab = c.active?;
    if floating() || c.state.split_of(tab.id.as_str()).is_some() {
        return None;
    }
    row_look::container_mark(c.state, tab)
}

#[derive(IntoElement)]
struct SelectedShape {
    p: crate::look::Palette,
    width: f32,
    band: Option<Hsla>,
    container: Option<row_look::ContainerMark>,
    floating: bool,
}

impl RenderOnce for SelectedShape {
    fn render(self, window: &mut gpui::Window, _: &mut gpui::App) -> impl IntoElement {
        let device = crate::scale::current() * window.scale_factor();
        selected_shape_on(
            &self.p,
            self.width,
            self.band,
            self.container,
            self.floating,
            device,
        )
    }
}

fn selected_container_wash(
    mark: row_look::ContainerMark,
    grid: &SelectedGrid,
) -> Option<gpui::Div> {
    let layer = div()
        .debug_selector(|| "strip-selected-container".into())
        .absolute()
        .left(px(grid.inset));
    match mark.style {
        ContainerIndicator::Tint => None,
        ContainerIndicator::Glossy => Some(
            layer
                .top(px(grid.top))
                .w(px(grid.body))
                .h(px(grid.bottom - grid.top))
                .rounded_t(px(tab_radius()))
                .bg(linear_gradient(
                    180.,
                    linear_color_stop(mark.color.opacity(row_look::CONTAINER_GLOSS_ALPHA), 0.),
                    linear_color_stop(mark.color.opacity(0.), 1.),
                )),
        ),
        ContainerIndicator::Lines => Some(
            layer
                .top(px(ITEM_TOP + row_look::CONTAINER_LINE_INSET))
                .w(px(row_look::CONTAINER_LINE_WIDTH))
                .h(px(ITEM_HEIGHT - row_look::CONTAINER_LINE_INSET * 2.0))
                .rounded_r(px(row_look::CONTAINER_LINE_WIDTH))
                .bg(mark.color),
        ),
    }
}

fn selected_fills(
    p: &crate::look::Palette,
    band: Option<Hsla>,
    container: Option<row_look::ContainerMark>,
    floating: bool,
) -> Vec<Hsla> {
    let mut fills = vec![p.card];
    if floating {
        return fills;
    }
    fills.extend(band);
    fills.extend(
        container
            .filter(|mark| mark.style == ContainerIndicator::Tint)
            .map(|mark| mark.color.opacity(row_look::CONTAINER_TINT_ALPHA)),
    );
    fills
}

fn chip_favicon_lift(
    c: &Chrome,
    favicon: &Favicon,
    active: bool,
    band: Option<Hsla>,
    container: Option<row_look::ContainerMark>,
) -> ardia_theme::FaviconLift {
    if active {
        selected_chip_lift(c.look, favicon, band, container, floating())
    } else {
        row_look::favicon_lift(c.look, favicon)
    }
}

pub(crate) fn selected_chip_lift(
    look: &crate::look::Look,
    favicon: &Favicon,
    band: Option<Hsla>,
    container: Option<row_look::ContainerMark>,
    floating: bool,
) -> ardia_theme::FaviconLift {
    let fills = selected_fills(&look.p, band, container, floating);
    row_look::favicon_lift_on(look, favicon, row_look::surfaces_under(look, &fills))
}

fn selected_shape_on(
    p: &crate::look::Palette,
    width: f32,
    band: Option<Hsla>,
    container: Option<row_look::ContainerMark>,
    floating: bool,
    device: f32,
) -> AnyElement {
    if floating {
        return div()
            .absolute()
            .left_0()
            .top(px(ITEM_TOP))
            .w(px(width))
            .h(px(ITEM_HEIGHT))
            .rounded(px(tab_radius()))
            .border(px(CHIP_HAIRLINE))
            .border_color(if p.dark {
                gpui::white().opacity(0.15)
            } else {
                gpui::black().opacity(0.08)
            })
            .bg(p.card)
            .into_any_element();
    }
    let fills = selected_fills(p, band, container, false);
    let grid = selected_grid(width, device);
    let container_wash = container.and_then(|mark| selected_container_wash(mark, &grid));
    let rim = if p.dark {
        gpui::white().opacity(0x3B as f32 / 255.0)
    } else {
        gpui::white().opacity(0xFA as f32 / 255.0)
    };
    let flare = |x: f32, right: bool, color: Hsla| {
        let outer = grid.flare * 2.0;
        div()
            .debug_selector(move || {
                format!(
                    "strip-selected-foot:{}",
                    if right { "right" } else { "left" }
                )
            })
            .absolute()
            .left(px(x))
            .top(px(grid.bottom - grid.flare))
            .size(px(grid.flare))
            .overflow_hidden()
            .child(
                div()
                    .absolute()
                    .left(px(if right { grid.flare - outer } else { -outer }))
                    .top(px(-outer))
                    .size(px(outer * 2.0))
                    .rounded_full()
                    .border(px(grid.flare))
                    .border_color(color),
            )
    };
    let rim_top = TAB_TOP - 0.5;
    let side_top = rim_top + tab_radius();
    let side_end = rim_top + RIM_HEIGHT;
    let side_alpha = 1.0 - tab_radius() / RIM_HEIGHT;
    let side = |left: f32| {
        div()
            .absolute()
            .left(px(left))
            .top(px(side_top))
            .w(px(RIM_WIDTH))
            .h(px((side_end - side_top).max(0.0)))
            .bg(linear_gradient(
                180.0,
                linear_color_stop(rim.opacity(side_alpha), 0.0),
                linear_color_stop(rim.opacity(0.0), 1.0),
            ))
    };
    div()
        .absolute()
        .left_0()
        .top_0()
        .w(px(width))
        .h(px(STRIP_HEIGHT))
        .children(fills.into_iter().map(move |fill| {
            div()
                .absolute()
                .inset_0()
                .child(
                    div()
                        .debug_selector(|| "strip-selected-body".into())
                        .absolute()
                        .left(px(grid.inset))
                        .top(px(grid.top))
                        .w(px(grid.body))
                        .h(px(grid.bottom - grid.top))
                        .rounded_t(px(tab_radius()))
                        .bg(fill),
                )
                .child(flare(grid.inset - grid.flare, false, fill))
                .child(flare(grid.inset + grid.body, true, fill))
        }))
        .children(container_wash)
        .child(
            div()
                .absolute()
                .left_0()
                .top(px(rim_top))
                .w(px(width))
                .h(px(tab_radius() + 0.5))
                .overflow_hidden()
                .child(
                    div()
                        .absolute()
                        .left_0()
                        .top_0()
                        .w(px(width))
                        .h(px(RIM_HEIGHT * 2.0))
                        .rounded(px(tab_radius() + 0.5))
                        .border(px(RIM_WIDTH))
                        .border_color(rim),
                ),
        )
        .child(side(0.0))
        .child(side(width - RIM_WIDTH))
        .into_any_element()
}

fn item_row(
    c: &Chrome,
    id: SharedString,
    hoverable: bool,
    inset: Option<f32>,
) -> gpui::Stateful<gpui::Div> {
    chip_row(c.p, id, hoverable, inset)
}

pub(crate) fn chip_row(
    p: &crate::look::Palette,
    id: SharedString,
    hoverable: bool,
    inset: Option<f32>,
) -> gpui::Stateful<gpui::Div> {
    let p = *p;
    div()
        .id(id)
        .absolute()
        .left_0()
        .right_0()
        .top(px(ITEM_TOP))
        .h(px(ITEM_HEIGHT))
        .flex()
        .items_center()
        .pl(px(inset.unwrap_or(CHIP_PAD_LEFT)))
        .pr(px(inset.unwrap_or(CHIP_PAD_RIGHT)))
        .rounded(px(tab_radius()))
        .when(hoverable, move |this| {
            this.hover(move |s| s.bg(p.tab_hover))
                .active(move |s| s.bg(p.tab_pressed))
        })
}

fn press_handlers(
    c: &Chrome,
    tab: &Tab,
    this: gpui::Stateful<gpui::Div>,
) -> gpui::Stateful<gpui::Div> {
    press_handlers_in(c, tab, this, None)
}

pub const CLOSE_AFTER_SELECT: std::time::Duration = std::time::Duration::from_millis(500);
pub const TAB_CLICK_SLOP: f32 = 10.0;

#[derive(Clone, Debug, PartialEq)]
struct SwitchPress {
    window: String,
    tab: TabId,
    at: std::time::Instant,
    point: gpui::Point<gpui::Pixels>,
}

thread_local! {
    static SWITCH_PRESS: RefCell<Option<SwitchPress>> = const { RefCell::new(None) };
}

fn note_switch_press(window: &str, tab: &TabId, point: gpui::Point<gpui::Pixels>) {
    SWITCH_PRESS.with(|press| {
        *press.borrow_mut() = Some(SwitchPress {
            window: window.to_owned(),
            tab: tab.clone(),
            at: motion_clock::now(),
            point,
        })
    });
}

pub fn switched_by_press_within(
    window: &str,
    tab: &TabId,
    within: std::time::Duration,
    point: gpui::Point<gpui::Pixels>,
) -> bool {
    SWITCH_PRESS.with(|press| {
        press.borrow().as_ref().is_some_and(|press| {
            let (dx, dy) = (
                crate::scale::points(point.x - press.point.x),
                crate::scale::points(point.y - press.point.y),
            );
            press.window == window
                && &press.tab == tab
                && motion_clock::since(press.at) < within
                && dx.hypot(dy) < TAB_CLICK_SLOP
        })
    })
}

fn press_handlers_in(
    c: &Chrome,
    tab: &Tab,
    this: gpui::Stateful<gpui::Div>,
    dock: Option<(usize, Vec<Vec<TabId>>)>,
) -> gpui::Stateful<gpui::Div> {
    let pick = c.emit.clone();
    let close = c.emit.clone();
    let menu = c.emit.clone();
    let drop_emit = c.emit.clone();
    let id = tab.id.clone();
    let middle = tab.id.clone();
    let menu_id = tab.id.clone();
    let before = tab.id.clone();
    let dock_key = c.window.id.as_str().to_owned();
    let strip_key = c.window.id.as_str().to_owned();
    let card_shown = c.state.settings.show_tab_hover_menu;
    let card_window = c.window.id.as_str().to_owned();
    let card_tab = tab.id.clone();
    let press_window = c.window.id.as_str().to_owned();
    let press_tab = tab.id.clone();
    let press_switches = !c.is_active(&tab.id);
    let pick_window = c.window.id.clone();
    let card_other_profile = tab.profile_id != c.window.profile_id;
    let close_key = chip_hover_key(c.window.id.as_str());
    let close_item = tab.id.clone();
    let close_redraw = crate::window::panes::redraw_part();
    let split_members: Vec<TabId> = c
        .state
        .split_of(tab.id.as_str())
        .map(|s| s.tab_ids())
        .unwrap_or_default();
    let drop_store = c.host.store().clone();
    let in_folder = ardia_state::groups::innermost_group_of(&c.state.groups, tab.id.as_str())
        .is_some_and(|inner| ardia_state::groups::depth(&c.state.groups, inner.as_str()) > 0);
    let drop_window = c.window.id.clone();
    let drag_window = c.window.id.clone();
    let drag_split_members = split_members.clone();
    let ghost_window_id = c.window.id.clone();
    let payload = drag_payload(c, tab);
    let defer_pick = crate::sidebar::tab_row::shows_another_split(c, &tab.id);
    let deferred_pick = {
        let emit = c.emit.clone();
        let id = tab.id.clone();
        let window_key = c.window.id.as_str().to_owned();
        let pick_window = c.window.id.clone();
        move |event: &gpui::ClickEvent, window: &mut gpui::Window, cx: &mut gpui::App| {
            if let gpui::ClickEvent::Mouse(click) = event {
                let clicks = crate::click_chain::click(
                    &crate::sidebar::tab_row::tab_press_target(&id),
                    event,
                    window,
                );
                if !crate::sidebar::tab_row::plain_press(&click.down, clicks) {
                    return;
                }
                note_switch_press(&window_key, &id, click.up.position);
                crate::sidebar::strip_counts::note_pick(&pick_window, motion_clock::now());
            }
            emit.send(
                Msg::PickTab {
                    tab: id.clone(),
                    toggle: false,
                    range: false,
                },
                window,
                cx,
            );
        }
    };
    this.child(crate::sidebar::strip_hover::anchor_probe(
        c.window.id.as_str(),
        &tab.id,
    ))
    .on_hover(move |hovered, window, cx| {
        crate::sidebar::row_look::set_hovered(
            &close_key,
            close_item.as_str(),
            *hovered,
            close_redraw,
            window,
            cx,
        );
        crate::sidebar::strip_hover::chip_hovered(
            &card_window,
            &card_tab,
            crate::sidebar::strip_hover::Chip {
                hovered: *hovered,
                cards_on: card_shown,
                other_profile: card_other_profile,
            },
            window,
            cx,
        )
    })
    .on_mouse_down(MouseButton::Left, move |event, window, cx| {
        cx.stop_propagation();
        crate::sidebar::strip_hover::chip_pressed(&press_window, &press_tab, window, cx);
        let clicks = crate::click_chain::down(
            &crate::sidebar::tab_row::tab_press_target(&press_tab),
            event,
            window,
        );
        if defer_pick && crate::sidebar::tab_row::plain_press(event, clicks) {
            return;
        }
        if press_switches
            && !crate::keybindings::primary_held(&event.modifiers)
            && !event.modifiers.shift
        {
            note_switch_press(&press_window, &press_tab, event.position);
            crate::sidebar::strip_counts::note_pick(&pick_window, motion_clock::now());
        }
        if event.modifiers.alt
            && event.modifiers.shift
            && !crate::keybindings::primary_held(&event.modifiers)
        {
            pick.send(Msg::PickTabIntoGroup(id.clone()), window, cx);
            return;
        }
        pick.send(
            Msg::PickTab {
                tab: id.clone(),
                toggle: crate::keybindings::primary_held(&event.modifiers),
                range: event.modifiers.shift,
            },
            window,
            cx,
        );
    })
    .on_mouse_down(MouseButton::Middle, {
        let close = close.clone();
        let middle = middle.clone();
        move |_, window, cx| {
            cx.stop_propagation();
            close.send(Msg::MiddlePressTab(middle.clone()), window, cx);
        }
    })
    .on_mouse_up(MouseButton::Middle, {
        let close = close.clone();
        let middle = middle.clone();
        move |_, window, cx| {
            cx.stop_propagation();
            close.send(
                Msg::MiddleReleaseTab {
                    tab: middle.clone(),
                    direct_close: false,
                },
                window,
                cx,
            );
        }
    })
    .on_mouse_up_out(MouseButton::Middle, move |_, window, cx| {
        close.send(Msg::MiddleCancelTab(middle.clone()), window, cx);
    })
    .when(defer_pick, |this| this.on_click(deferred_pick))
    .on_mouse_down(MouseButton::Right, move |event, window, cx| {
        cx.stop_propagation();
        menu.send(
            Msg::Menu(Some((MenuTarget::Tab(menu_id.clone()), event.position))),
            window,
            cx,
        );
    })
    .when(!in_folder, |this| {
        this.on_drag(payload, move |drag, _, window, cx| {
            crate::content::split_view::note_strip_drag(&strip_key, &drag.tab);
            let drag = drag.clone();
            let pointer = crate::scale::logical_point(window.mouse_position());
            if let Some((index, cells)) = &dock {
                crate::sidebar::dock_drag::begin(
                    &strip_key,
                    *index,
                    cells.clone(),
                    false,
                    pointer.0,
                );
            } else {
                crate::sidebar::strip_drag::begin_local(
                    &drag_window,
                    &drag.tab,
                    drag_split_members.clone(),
                    pointer,
                );
            }
            let inner = cx.new(|_| TabDragGhost::new(drag));
            let window = strip_key.clone();
            let window_id = ghost_window_id.clone();
            cx.new(|_| DockGhost {
                window,
                window_id,
                inner: Some(inner.into()),
            })
        })
    })
    .on_drop(move |drag: &TabDrag, window, cx| {
        if dock_commit(&dock_key, &drop_emit, window, cx) {
            return;
        }
        if local_commit(&drop_window, &drop_emit, window, cx) {
            return;
        }
        if !split_members.contains(&drag.tab) {
            drop_emit.send(
                Msg::Store(Action::RemoveFromSplit {
                    tab: drag.tab.clone(),
                }),
                window,
                cx,
            );
        }
        let state = drop_store.snapshot();
        let lane = drop_lane(&state, drop_window.as_str(), &before);
        send_strip_drop(
            &drop_emit,
            &drop_window,
            &drag.tab,
            strip_drop(lane.as_ref(), &drag.tab, &before),
            window,
            cx,
        );
    })
}

fn retarget_local_later(
    window_id: WindowId,
    after: std::time::Duration,
    win: &mut gpui::Window,
    cx: &mut gpui::App,
) {
    win.spawn(cx, async move |cx| {
        cx.background_executor().timer(after).await;
        let _ = cx.update(|window, cx| {
            let now = crate::sidebar::motion_clock::now();
            let (changed, next) = crate::sidebar::strip_drag::retarget_local(&window_id, now);
            if changed {
                window.refresh();
            }
            if let Some(after) = next {
                retarget_local_later(window_id, after, window, cx);
            }
        });
    })
    .detach();
}

fn local_commit(
    window_id: &WindowId,
    emit: &crate::msg::Emit,
    window: &mut gpui::Window,
    cx: &mut gpui::App,
) -> bool {
    let now = crate::sidebar::motion_clock::now();
    let Some(drop) = crate::sidebar::strip_drag::take_local_drop(window_id, now) else {
        return false;
    };
    let in_multi_split = drop.from_split.len() > 1;
    match drop.spot {
        crate::sidebar::strip_drag::StripSpot::Move(to) => {
            if drop.from == Some(to) && !in_multi_split {
                window.refresh();
                return true;
            }
            if in_multi_split {
                emit.send(
                    Msg::Store(Action::RemoveFromSplit {
                        tab: drop.tab.clone(),
                    }),
                    window,
                    cx,
                );
            }
            let rest: Vec<&crate::sidebar::strip_drag::StripSlot> = drop
                .slots
                .iter()
                .enumerate()
                .filter(|(i, _)| Some(*i) != drop.from)
                .map(|(_, s)| s)
                .collect();
            let before = rest
                .get(to)
                .and_then(|s| s.tabs.iter().find(|t| *t != &drop.tab).cloned());
            emit.send(
                Msg::DropTab {
                    tab: drop.tab.clone(),
                    before: None,
                    group: None,
                    pin: Some(false),
                },
                window,
                cx,
            );
            emit.send(
                Msg::Store(Action::MoveTabs {
                    tabs: vec![drop.tab],
                    window: window_id.clone(),
                    before,
                }),
                window,
                cx,
            );
        }
        crate::sidebar::strip_drag::StripSpot::Group(target) => {
            if in_multi_split && !drop.from_split.contains(&target) {
                emit.send(
                    Msg::Store(Action::RemoveFromSplit {
                        tab: drop.tab.clone(),
                    }),
                    window,
                    cx,
                );
            }
            let mut tabs = drop
                .slots
                .iter()
                .find_map(|s| match &s.kind {
                    crate::sidebar::strip_drag::SlotKind::Split { lead, panes, .. }
                        if lead == &target =>
                    {
                        Some(panes.clone())
                    }
                    _ => None,
                })
                .unwrap_or_else(|| vec![target.clone()]);
            if !tabs.contains(&drop.tab) {
                tabs.push(drop.tab.clone());
            }
            emit.send(
                Msg::DropTab {
                    tab: drop.tab,
                    before: Some(target),
                    group: None,
                    pin: Some(false),
                },
                window,
                cx,
            );
            emit.send(
                Msg::Store(Action::CreateGroup {
                    tabs,
                    name: String::new(),
                }),
                window,
                cx,
            );
        }
        crate::sidebar::strip_drag::StripSpot::IntoGroup(group) => {
            if in_multi_split {
                emit.send(
                    Msg::Store(Action::RemoveFromSplit {
                        tab: drop.tab.clone(),
                    }),
                    window,
                    cx,
                );
            }
            emit.send(
                Msg::DropTab {
                    tab: drop.tab,
                    before: None,
                    group: Some(group),
                    pin: Some(false),
                },
                window,
                cx,
            );
        }
        crate::sidebar::strip_drag::StripSpot::Split(target, half) => {
            let split_slot = drop.slots.iter().find_map(|s| match &s.kind {
                crate::sidebar::strip_drag::SlotKind::Split {
                    lead,
                    panes,
                    full,
                    stacked,
                } if lead == &target => Some((panes.clone(), *full, *stacked)),
                _ => None,
            });
            match split_slot {
                Some((_, true, _)) => {
                    emit.send(
                        Msg::Store(crate::content::split_view::maxed_out_toast(window_id)),
                        window,
                        cx,
                    );
                }
                Some((panes, false, stacked)) => {
                    let anchor = match half {
                        crate::sidebar::drag::SplitHalf::Left => panes.first().cloned(),
                        crate::sidebar::drag::SplitHalf::Right => panes.last().cloned(),
                    };
                    if let Some(anchor) = anchor {
                        let side = match (half, stacked) {
                            (crate::sidebar::drag::SplitHalf::Left, false) => {
                                ardia_state::splits::SplitSide::Left
                            }
                            (crate::sidebar::drag::SplitHalf::Right, false) => {
                                ardia_state::splits::SplitSide::Right
                            }
                            (crate::sidebar::drag::SplitHalf::Left, true) => {
                                ardia_state::splits::SplitSide::Top
                            }
                            (crate::sidebar::drag::SplitHalf::Right, true) => {
                                ardia_state::splits::SplitSide::Bottom
                            }
                        };
                        emit.send(
                            Msg::Store(Action::DropIntoSplit {
                                tab: drop.tab,
                                anchor,
                                side,
                            }),
                            window,
                            cx,
                        );
                    }
                }
                None => {
                    let side = match half {
                        crate::sidebar::drag::SplitHalf::Left => {
                            ardia_state::splits::SplitSide::Left
                        }
                        crate::sidebar::drag::SplitHalf::Right => {
                            ardia_state::splits::SplitSide::Right
                        }
                    };
                    emit.send(
                        Msg::Store(Action::DropIntoSplit {
                            tab: drop.tab,
                            anchor: target,
                            side,
                        }),
                        window,
                        cx,
                    );
                }
            }
        }
    }
    window.refresh();
    true
}

fn strip_group_drop_ring(c: &Chrome, shown: f32) -> AnyElement {
    let tokens = crate::sidebar::row_look::tokens_of(c);
    let (alpha, y, blur) = crate::sidebar::tab_row::GROUP_LIFT;
    div()
        .absolute()
        .left_0()
        .right_0()
        .top(px(ITEM_TOP))
        .h(px(ITEM_HEIGHT))
        .debug_selector(|| "strip-group-drop-ring".into())
        .rounded(px(tab_radius()))
        .border(px(crate::sidebar::tab_row::GROUP_RING_WIDTH))
        .border_color(tokens.drop_mark)
        .bg(tokens.folder_drop_fill)
        .shadow(vec![crate::primitives::controls::shadow(
            gpui::Hsla::black().opacity(alpha),
            y,
            blur,
        )])
        .opacity(shown)
        .flex()
        .items_center()
        .justify_end()
        .pr(px(CHIP_PAD_RIGHT + 2.0))
        .child(icon(
            Icon::Folder,
            crate::sidebar::tab_row::GROUP_GLYPH,
            tokens.drop_mark,
        ))
        .into_any_element()
}

fn strip_split_preview(
    c: &Chrome,
    tab: &Tab,
    look: crate::sidebar::drag::PreviewLook,
    active: bool,
) -> AnyElement {
    let (rest, empty) = crate::sidebar::drag::active_pane_tones(c);
    let inset = 3.0f32;
    let gap = 3.0f32;
    let corner = (tab_radius() - inset).max(0.0);
    let height = ITEM_HEIGHT - inset * 2.0;
    let total_width = look.width.unwrap_or(MAX_CHIP);
    let slot_w = ((total_width - inset * 2.0 - gap) / 2.0).max(0.0);
    let pitch = slot_w + gap;
    let compact = slot_w < 44.0;
    let pane = div()
        .h(px(height))
        .rounded(px(corner))
        .bg(rest)
        .px(px(if compact { 2.0 } else { 5.0 }))
        .flex()
        .items_center()
        .when(compact, |d| d.justify_center())
        .gap(px(4.))
        .child(render_favicon(&c.favicon(tab), 14.0, c.p))
        .when(!compact, |d| {
            d.child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(fade_label(tab_title(tab), c.p.text_tab, 11.0)),
            )
        });
    let dragged = crate::sidebar::strip_drag::local_dragged(&c.window.id)
        .and_then(|id| c.state.tab(id.as_str()).cloned());
    let slot = div()
        .h(px(height))
        .rounded(px(corner))
        .bg(empty)
        .px(px(if compact { 2.0 } else { 5.0 }))
        .flex()
        .items_center()
        .when(compact, |d| d.justify_center())
        .gap(px(4.))
        .when_some(dragged, |d, moving| {
            d.child(render_favicon(&c.favicon(&moving), 14.0, c.p))
                .when(!compact, |d| {
                    d.child(div().flex_1().min_w_0().child(fade_label(
                        tab_title(&moving),
                        c.p.text_selected,
                        11.0,
                    )))
                })
        });
    let place = |x: f32, d: gpui::Div| {
        d.absolute()
            .top(px(inset))
            .left(px(inset + x))
            .w(px(slot_w))
            .flex_none()
    };
    div()
        .absolute()
        .left_0()
        .right_0()
        .top(px(ITEM_TOP))
        .h(px(ITEM_HEIGHT))
        .debug_selector(|| "strip-split-preview".into())
        .rounded(px(tab_radius()))
        .when(!active, |d| d.bg(c.p.tab_selected))
        .opacity(look.shown)
        .child(place((1.0 - look.to_left) * pitch, slot))
        .child(place(look.to_left * pitch, pane))
        .into_any_element()
}

fn send_strip_drop(
    emit: &crate::msg::Emit,
    window_id: &WindowId,
    tab: &TabId,
    drop: StripDrop,
    window: &mut gpui::Window,
    cx: &mut gpui::App,
) {
    match drop {
        StripDrop::Onto { before, group } => emit.send(
            Msg::DropTab {
                tab: tab.clone(),
                before: Some(before),
                group,
                pin: Some(false),
            },
            window,
            cx,
        ),
        StripDrop::Beside { before } => {
            ardia_telemetry::counts::count("tab_strip_drops_beside_groups");
            emit.send(
                Msg::DropTab {
                    tab: tab.clone(),
                    before: None,
                    group: None,
                    pin: Some(false),
                },
                window,
                cx,
            );
            emit.send(
                Msg::Store(Action::MoveTabs {
                    tabs: vec![tab.clone()],
                    window: window_id.clone(),
                    before,
                }),
                window,
                cx,
            );
        }
    }
}

fn group_drop(
    c: &Chrome,
    group: &GroupId,
) -> impl Fn(&TabDrag, &mut gpui::Window, &mut gpui::App) + 'static {
    let emit = c.emit.clone();
    let store = c.host.store().clone();
    let window_id = c.window.id.clone();
    let group = group.clone();
    move |drag: &TabDrag, window, cx| {
        if local_commit(&window_id, &emit, window, cx) {
            return;
        }
        let state = store.snapshot();
        let (first, next) = state
            .window(window_id.as_str())
            .and_then(|w| {
                let members = state.group(group.as_str())?;
                let member_set: HashSet<&TabId> = members.tab_ids.iter().collect();
                let at = w.tab_ids.iter().position(|t| member_set.contains(t))?;
                Some((w.tab_ids.get(at).cloned(), w.tab_ids.get(at + 1).cloned()))
            })
            .unwrap_or_default();
        send_strip_drop(
            &emit,
            &window_id,
            &drag.tab,
            StripDrop::Beside {
                before: if first.as_ref() == Some(&drag.tab) {
                    next
                } else {
                    first
                },
            },
            window,
            cx,
        );
    }
}

fn folder_drop(
    c: &Chrome,
    tabs: &[TabId],
) -> impl Fn(&TabDrag, &mut gpui::Window, &mut gpui::App) + 'static {
    let emit = c.emit.clone();
    let store = c.host.store().clone();
    let window_id = c.window.id.clone();
    let tabs = tabs.to_vec();
    move |drag: &TabDrag, window, cx| {
        crate::sidebar::strip_drag::cancel_local(&window_id);
        let state = store.snapshot();
        let tab_set: HashSet<&TabId> = tabs.iter().collect();
        let target = state
            .window(window_id.as_str())
            .and_then(|w| w.tab_ids.iter().find(|t| tab_set.contains(t)).cloned());
        if let Some(target) = target {
            let lane = drop_lane(&state, window_id.as_str(), &target);
            send_strip_drop(
                &emit,
                &window_id,
                &drag.tab,
                strip_drop(lane.as_ref(), &drag.tab, &target),
                window,
                cx,
            );
        }
    }
}

fn chip_hover_key(window: &str) -> String {
    format!("{window}:strip")
}

fn tab_chip(c: &Chrome, tab: &Tab, width: f32) -> AnyElement {
    tab_chip_tucked(c, tab, width, None)
}

fn tuck_target(c: &Chrome, group: &GroupId) -> Option<TabId> {
    let members: HashSet<&TabId> = c.state.group(group.as_str())?.tab_ids.iter().collect();
    c.state
        .view_tabs(c.window.id.as_str(), None)
        .into_iter()
        .filter(|t| !members.contains(&t.id))
        .max_by_key(|t| t.last_active_at)
        .map(|t| t.id.clone())
}

thread_local! {
    static FLOATING: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

pub(crate) fn floating() -> bool {
    FLOATING.with(|f| f.get())
}

fn strip_still() -> bool {
    crate::sidebar::motion_clock::still()
}

pub(crate) fn speaker_badge_symbol(muted: bool, color: Hsla) -> AnyElement {
    crate::primitives::icons::symbol_icon(
        if muted {
            "speaker.slash.fill"
        } else {
            "speaker.wave.2.fill"
        },
        if muted {
            Icon::SpeakerSlash
        } else {
            Icon::Speaker
        },
        7.,
        color,
    )
    .fit_within(AUDIO_BADGE - 2.0, AUDIO_BADGE - 2.0)
    .into_any_element()
}

pub(crate) fn speaker_badge_disc(tint: Hsla) -> gpui::Div {
    div()
        .absolute()
        .right(px(-AUDIO_BADGE_OVERHANG))
        .bottom(px(-AUDIO_BADGE_OVERHANG))
        .size(px(AUDIO_BADGE))
        .rounded(px(AUDIO_BADGE / 2.0))
        .bg(tint)
        .flex()
        .items_center()
        .justify_center()
}

fn favicon_speaker_badge(
    c: &Chrome,
    tab: &Tab,
    id: &'static str,
    speaker_frame: crate::sidebar::tab_badge_motion::SpeakerFrame,
    sound: bool,
) -> AnyElement {
    let badge_symbol = |muted: bool| speaker_badge_symbol(muted, c.p.text_tab);
    let glyph = div()
        .relative()
        .size(px(AUDIO_BADGE - 2.0))
        .flex()
        .items_center()
        .justify_center()
        .when(speaker_frame.swap < 0.999, |inner| {
            inner.child(
                div()
                    .absolute()
                    .inset_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .opacity(1.0 - speaker_frame.swap)
                    .scale(speaker_frame.outgoing_scale())
                    .child(badge_symbol(!speaker_frame.muted)),
            )
        })
        .child(
            div()
                .flex()
                .items_center()
                .justify_center()
                .opacity(speaker_frame.swap)
                .scale(speaker_frame.incoming_scale())
                .child(badge_symbol(speaker_frame.muted)),
        )
        .into_any_element();
    if sound {
        crate::sidebar::tab_row::speaker_badge(
            c,
            tab,
            crate::sidebar::tab_row::SpeakerBadge {
                id,
                size: (AUDIO_BADGE, AUDIO_BADGE),
                radius: AUDIO_BADGE / 2.0,
                backing: Some(hsla(c.look.theme.window_tint[0])),
            },
            glyph,
        )
        .absolute()
        .right(px(-AUDIO_BADGE_OVERHANG))
        .bottom(px(-AUDIO_BADGE_OVERHANG))
        .opacity(speaker_frame.presence)
        .scale(speaker_frame.scale())
        .when(speaker_frame.moving, |d| {
            d.child(crate::sidebar::tab_row::frame_pump())
        })
        .into_any_element()
    } else {
        speaker_badge_disc(hsla(c.look.theme.window_tint[0]))
            .opacity(speaker_frame.presence)
            .scale(speaker_frame.scale())
            .child(glyph)
            .when(speaker_frame.moving, |d| {
                d.child(crate::sidebar::tab_row::frame_pump())
            })
            .into_any_element()
    }
}

fn tab_chip_tucked(c: &Chrome, tab: &Tab, width: f32, tuck: Option<TabId>) -> AnyElement {
    let active = c.is_active(&tab.id);
    let surface = c.surface();
    let c = if active { &surface } else { c };
    let p = *c.p;
    let compact = tuck.is_none() && chip_compact(active, width);
    let closable = active || tuck.is_some() || width >= CLOSE_MIN_CHIP;
    let band = if active && !floating() {
        site_band(c, tab)
    } else {
        None
    };
    let site_ink = band.map(|_| crate::content::toolbar::ink_for(c, Some(tab)));
    let ink = match site_ink {
        Some(site) => site.text,
        None if active => p.tab_selected_text,
        None => p.text_tab,
    };
    let hovered = crate::sidebar::row_look::is_hovered(
        &chip_hover_key(c.window.id.as_str()),
        tab.id.as_str(),
    );
    let marks = crate::sidebar::row_look::shown_marks(c.state, tab, active, hovered);
    let favicon = c.favicon(tab);
    let ink = marks.title_ink(ink);
    let closing = closable && !compact && hovered;
    let inset = compact.then(|| (width - FAVICON) / 2.0);
    let mute = ardia_state::mute::mute_state(c.state, tab);
    let sound = tab.live.audible || mute.is_some();
    let speaker_frame = crate::sidebar::tab_badge_motion::speaker(
        c.window.id.as_str(),
        &tab.id,
        sound,
        mute.is_some(),
    );
    let close_tip = crate::content::find_bar::with_shortcut(
        "Close Tab",
        active
            .then(|| crate::keybindings::hint(c.state, "closeTab"))
            .flatten(),
    );
    let renaming = c.renaming_tab(&tab.id);
    let container = row_look::container_mark(c.state, tab);
    let surface_wash = if active {
        active_container_wash(c)
    } else {
        None
    };
    let lift = chip_favicon_lift(c, &favicon, active, band, surface_wash);
    let row = item_row(
        c,
        SharedString::from(format!("strip-row:{}", tab.id)),
        !active,
        inset,
    )
    .when_some(
        container.filter(|_| surface_wash.is_none()),
        |this, mark| {
            this.child(
                row_look::container_wash(mark, tab_radius()).debug_selector({
                    let id = tab.id.clone();
                    move || format!("strip-container:{id}")
                }),
            )
        },
    )
    .child(
        div()
            .debug_selector({
                let id = tab.id.clone();
                move || format!("strip-icon:{id}")
            })
            .flex_none()
            .relative()
            .when(marks.icon_dimmed(), |this| {
                this.opacity(marks.icon_opacity(&lift))
            })
            .children(row_look::favicon_chip(&lift, FAVICON))
            .child(crate::media::tab_badges::with_badges(
                c,
                tab,
                FAVICON,
                render_favicon(&favicon, FAVICON, c.p),
            ))
            .when(
                compact && speaker_frame.visible() && c.host.tab_capture(&tab.id).is_none(),
                |this| {
                    this.child(favicon_speaker_badge(
                        c,
                        tab,
                        "strip-badge-mute",
                        speaker_frame,
                        sound,
                    ))
                },
            ),
    )
    .when(!compact && speaker_frame.visible(), |this| {
        let glyph = crate::sidebar::tab_row::animated_speaker_glyph(
            speaker_frame,
            11.,
            site_ink.map_or(p.text_tab, |s| s.icon),
        );
        let content = if sound {
            crate::sidebar::tab_row::speaker_badge(
                c,
                tab,
                crate::sidebar::tab_row::SpeakerBadge {
                    id: "strip-mute",
                    size: (16., 16.),
                    radius: 4.,
                    backing: None,
                },
                glyph,
            )
            .relative()
            .flex_none()
            .opacity(speaker_frame.presence)
            .scale(speaker_frame.scale())
            .into_any_element()
        } else {
            div()
                .flex_none()
                .size(px(16.))
                .flex()
                .items_center()
                .justify_center()
                .opacity(speaker_frame.presence)
                .scale(speaker_frame.scale())
                .child(glyph)
                .into_any_element()
        };
        this.child(
            div()
                .flex_none()
                .ml(px(CHIP_LABEL_GAP * speaker_frame.presence))
                .w(px(16. * speaker_frame.presence))
                .h(px(16.))
                .when(!sound, |d| d.overflow_hidden())
                .flex()
                .items_center()
                .justify_center()
                .child(content)
                .when(speaker_frame.moving, |d| {
                    d.child(crate::sidebar::tab_row::frame_pump())
                }),
        )
    })
    .when(renaming, |this| {
        this.child(
            div()
                .flex_1()
                .min_w(px(60.))
                .ml(px(CHIP_LABEL_GAP))
                .debug_selector(|| "rename-input".into())
                .child(c.rename_input.clone()),
        )
    })
    .when(!compact && !renaming, |this| {
        this.child(
            chip_title(
                crate::sidebar::strip_modes::short_title(&c.window.id, &tab.id)
                    .map(SharedString::from)
                    .unwrap_or_else(|| tab_title(tab)),
                ink,
                width,
            )
            .debug_selector({
                let id = tab.id.clone();
                move || format!("strip-title:{id}")
            }),
        )
    })
    .when(closing, |this| {
        this.child(div().flex_none().w(px(CLOSE_BOX))).child(
            div()
                .absolute()
                .right(px(CHIP_PAD_RIGHT))
                .top(px((ITEM_HEIGHT - CLOSE_BOX) / 2.0))
                .debug_selector({
                    let id = tab.id.clone();
                    move || format!("strip-close:{id}")
                })
                .child(
                    IconButton::new(
                        row_id("strip-close", tab.id.as_str()),
                        if tuck.is_some() {
                            Icon::Minus
                        } else {
                            Icon::XMark
                        },
                        c.p,
                    )
                    .glyph(CLOSE_GLYPH)
                    .square(CLOSE_BOX, tab_close_radius())
                    .centres_ink()
                    .color(site_ink.map_or(p.icon, |s| s.icon))
                    .tooltip(
                        if tuck.is_some() {
                            SharedString::new_static("Hide in Group")
                        } else {
                            close_tip
                        },
                        c.p,
                    )
                    .on_click({
                        let emit = c.emit.clone();
                        let window_key = c.window.id.as_str().to_owned();
                        let closed = tab.id.clone();
                        let msg = match tuck.clone() {
                            Some(target) => Msg::Store(Action::ActivateTab { tab: target }),
                            None => Msg::PressTabClose(tab.id.clone()),
                        };
                        move |event, window, cx| {
                            if switched_by_press_within(
                                &window_key,
                                &closed,
                                CLOSE_AFTER_SELECT,
                                event.position(),
                            ) {
                                ardia_telemetry::counts::count(
                                    "tab_strip_closes_after_select_ignored",
                                );
                                return;
                            }
                            emit.send(msg.clone(), window, cx);
                        }
                    }),
                ),
        )
    });
    let now = crate::sidebar::motion_clock::now();
    let split_look = crate::sidebar::strip_drag::split_preview(&c.window.id, &tab.id, width, now);
    let group_hold = crate::sidebar::strip_drag::group_preview(&c.window.id, &tab.id, now);
    let row = press_handlers(c, tab, row).when_some(split_look.as_ref(), |this, look| {
        this.opacity(1.0 - look.shown)
    });
    let paint_active = active
        && !crate::sidebar::active_indicator::strip_gliding_to(c.window.id.as_str(), &tab.id);
    chip_shell(row_id("strip", tab.id.as_str()), width)
        .debug_selector({
            let id = tab.id.clone();
            move || format!("strip-tab:{id}")
        })
        .when(paint_active, |this| {
            this.child(selected_shape(c, width, band, surface_wash))
        })
        .child(row)
        .when_some(split_look, |this, look| {
            this.child(strip_split_preview(c, tab, look, active))
        })
        .when_some(group_hold, |this, (shown, _)| {
            this.child(strip_group_drop_ring(c, shown))
        })
        .into_any_element()
}

fn split_chip(c: &Chrome, tabs: &[TabId], width: f32) -> AnyElement {
    let focused = tabs.iter().find(|t| c.is_active(t)).cloned();
    let active = focused.is_some();
    let surface = c.surface();
    let c = if active { &surface } else { c };
    let p = *c.p;
    let first = tabs.first().cloned().unwrap_or_else(|| TabId::new(""));
    let band_tab = focused.as_ref().unwrap_or(&first);
    let shown = c.state.tab(band_tab.as_str());
    let band = if active && !floating() {
        shown.and_then(|t| site_band(c, t))
    } else {
        None
    };
    let site = band.and(shown.map(|t| crate::content::toolbar::ink_for(c, Some(t))));
    let vertical = c
        .state
        .split_of(first.as_str())
        .is_some_and(|s| s.orientation == ardia_state::model::Orientation::Vertical);
    let visible = match focused.as_ref() {
        Some(active_id) => crate::sidebar::strip_layout::split_shown_tabs(tabs, active_id),
        None => tabs.iter().take(2).cloned().collect(),
    };
    let count = visible.len();
    let parts: Vec<AnyElement> = visible
        .iter()
        .enumerate()
        .filter_map(|(i, id)| {
            let tab = c.state.tab(id.as_str())?;
            let is_focused = c.is_active(id);
            let marks = crate::sidebar::row_look::shown_marks(
                c.state,
                tab,
                is_focused,
                crate::sidebar::row_look::is_hovered(
                    &chip_hover_key(c.window.id.as_str()),
                    id.as_str(),
                ),
            );
            let color = marks.title_ink(match site {
                Some(s) if is_focused => s.text,
                Some(s) => s.secondary,
                None if is_focused => p.tab_selected_text,
                None => p.text_tab,
            });
            let part = div()
                .id(row_id("strip-split-part", id.as_str()))
                .flex_1()
                .min_w_0()
                .h_full()
                .flex()
                .items_center()
                .when(i == 0, |this| this.pl(px(CHIP_PAD_LEFT)))
                .when(i + 1 == count, |this| this.pr(px(CHIP_PAD_RIGHT)))
                .when(i == 0, |this| {
                    this.child(div().flex_none().w(px(14.)).mr(px(4.)).child(icon(
                        if vertical {
                            Icon::SplitVertical
                        } else {
                            Icon::Split
                        },
                        11.,
                        site.map_or(p.text_secondary, |s| s.secondary),
                    )))
                })
                .when(i > 0, |this| {
                    this.child(
                        div()
                            .flex_none()
                            .mx(px(6.))
                            .w(px(0.5))
                            .h(px(16.))
                            .bg(site.map_or(p.text_tertiary, |s| s.divider)),
                    )
                })
                .child({
                    let favicon = c.favicon(tab);
                    let lift = chip_favicon_lift(c, &favicon, active, band, None);
                    div()
                        .flex_none()
                        .relative()
                        .when(marks.icon_dimmed(), |this| {
                            this.opacity(marks.icon_opacity(&lift))
                        })
                        .children(row_look::favicon_chip(&lift, FAVICON))
                        .child(render_favicon(&favicon, FAVICON, c.p))
                })
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .ml(px(CHIP_LABEL_GAP))
                        .debug_selector({
                            let id = id.clone();
                            move || format!("strip-split-title:{id}")
                        })
                        .child(fade_label(tab_title(tab), color, 12.)),
                );
            Some(press_handlers(c, tab, part).into_any_element())
        })
        .collect();
    let now = crate::sidebar::motion_clock::now();
    let split_look = crate::sidebar::strip_drag::split_preview(&c.window.id, &first, width, now);
    let group_hold = crate::sidebar::strip_drag::group_preview(&c.window.id, &first, now);
    let paint_active = active
        && !focused.as_ref().is_some_and(|id| {
            crate::sidebar::active_indicator::strip_gliding_to(c.window.id.as_str(), id)
        });
    div()
        .id(SharedString::from(format!("strip-split:{first}")))
        .flex_none()
        .relative()
        .w(px(width))
        .h(px(STRIP_HEIGHT))
        .when(paint_active, |this| {
            this.child(selected_shape(c, width, band, None))
        })
        .child(
            item_row(
                c,
                SharedString::from(format!("strip-split-row:{first}")),
                !active,
                Some(0.0),
            )
            .when_some(split_look.as_ref(), |this, look| {
                this.opacity(1.0 - look.shown)
            })
            .children(parts),
        )
        .when_some(split_look.zip(shown), |this, (look, tab)| {
            this.child(strip_split_preview(c, tab, look, active))
        })
        .when_some(group_hold, |this, (shown, _)| {
            this.child(strip_group_drop_ring(c, shown))
        })
        .into_any_element()
}

fn folder_member(c: &Chrome, id: &GroupId, tabs: &[TabId], tab_width: f32) -> AnyElement {
    let p = *c.p;
    let (tint, bare) = group_tint(c, id);
    let holding = tabs.iter().find(|t| c.is_active(t)).cloned();
    let label = group_name(c, id);
    let ink = if holding.is_some() {
        p.text
    } else {
        p.text_tab
    };
    let rest = tint.map_or(
        if bare {
            gpui::transparent_black()
        } else {
            p.pinned_resting
        },
        |t| t.opacity(0.22),
    );
    let hover = tint.map_or(p.tab_hover, |t| t.opacity(0.3));
    let menu_emit = c.emit.clone();
    let menu_group = id.clone();
    let actions_emit = c.emit.clone();
    let actions_group = id.clone();
    let face = div()
        .id(SharedString::from(format!("strip-folder:{id}")))
        .debug_selector({
            let id = id.clone();
            move || format!("strip-folder:{id}")
        })
        .absolute()
        .left_0()
        .top(px(MID - FOLDER_HEIGHT / 2.0))
        .h(px(FOLDER_HEIGHT))
        .pl(px(FOLDER_PAD_LEFT))
        .pr(px(FOLDER_PAD_RIGHT))
        .flex()
        .items_center()
        .rounded(px(8.))
        .border(px(CHIP_HAIRLINE))
        .border_color(if bare {
            gpui::transparent_black()
        } else {
            p.pinned_resting_stroke
        })
        .bg(rest)
        .hover(move |s| s.bg(hover))
        .active(move |s| s.bg(p.tab_pressed))
        .tooltip(tooltip(format!("{label}\nShow Folder").into(), c.p))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_click(move |event, window, cx| {
            ardia_telemetry::counts::count("tab_strip_folder_menu_opens");
            menu_emit.send(
                Msg::Menu(Some((
                    MenuTarget::StripFolder(menu_group.clone()),
                    event.position(),
                ))),
                window,
                cx,
            )
        })
        .on_drop(folder_drop(c, tabs))
        .on_mouse_down(MouseButton::Right, move |event, window, cx| {
            cx.stop_propagation();
            actions_emit.send(
                Msg::Menu(Some((
                    MenuTarget::Group(actions_group.clone()),
                    event.position,
                ))),
                window,
                cx,
            )
        })
        .child(strip_group_icon(c, id, false, tint))
        .child(
            div()
                .ml(px(FOLDER_TITLE_GAP))
                .max_w(px(FOLDER_TITLE_MAX))
                .truncate()
                .text_size(px(crate::primitives::tokens::type_size::small()))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(ink)
                .child(SharedString::from(label)),
        )
        .child(
            div()
                .ml(px(4.))
                .child(icon(Icon::ChevronDown, 8., ink.alpha(0.6))),
        );
    let chip = folder_chip_width(c, id);
    let held = holding.and_then(|t| c.state.tab(t.as_str()).cloned());
    div()
        .flex_none()
        .relative()
        .w(px(
            chip + held.as_ref().map_or(0.0, |_| MEMBERS_INSET + tab_width)
        ))
        .h(px(STRIP_HEIGHT))
        .child(face)
        .when_some(held, |this, tab| {
            this.child(
                div()
                    .absolute()
                    .left(px(chip + MEMBERS_INSET))
                    .top_0()
                    .child(tab_chip(c, &tab, tab_width)),
            )
        })
        .into_any_element()
}

struct StripCtx<'a> {
    active: TabId,
    widths: TabWidths,
    needs: &'a dyn Fn(&TabId) -> bool,
}

impl StripCtx<'_> {
    fn width_of(&self, tab: &TabId) -> f32 {
        if *tab == self.active {
            self.widths.selected
        } else if (self.needs)(tab) {
            self.widths.titled
        } else {
            self.widths.chip
        }
    }
}

fn split_chip_width(m: &Member, ctx: &StripCtx) -> f32 {
    crate::sidebar::strip_layout::shown_tabs(m, &ctx.active)
        .iter()
        .map(|t| ctx.width_of(t))
        .sum()
}

fn member(c: &Chrome, m: &Member, ctx: &StripCtx) -> Option<AnyElement> {
    match m {
        Member::Tab(id) => {
            let tab = c.state.tab(id.as_str())?;
            Some(tab_chip(c, tab, ctx.width_of(id)))
        }
        Member::Split { tabs, .. } => {
            let width = split_chip_width(m, ctx);
            Some(split_chip(c, tabs, width))
        }
        Member::Folder { id, tabs } => Some(folder_member(c, id, tabs, ctx.width_of(&ctx.active))),
    }
}

fn group_close(c: &Chrome, id: &GroupId) -> Option<(&'static str, &'static str, Msg)> {
    let root =
        ardia_state::groups::root(&c.state.groups, id.as_str()).unwrap_or_else(|| id.clone());
    let pinned = c.state.group(root.as_str()).is_some_and(|g| g.pinned);
    if !pinned {
        return Some((
            "xmark.square",
            "Close Group",
            Msg::Store(Action::CloseGroup { group: id.clone() }),
        ));
    }
    let open = c.state.group(id.as_str()).is_some_and(|g| {
        g.tab_ids
            .iter()
            .any(|t| c.state.tab(t.as_str()).is_some_and(|t| t.page.has_page()))
    });
    open.then(|| {
        (
            "minus.square",
            "Unload Tabs",
            Msg::Stores(ardia_state::group_unload::unload_group(
                c.state,
                id,
                ardia_state::group_unload::Minus::HiddenWhenFolded,
            )),
        )
    })
}

struct GroupView<'a> {
    id: &'a GroupId,
    collapsed: bool,
    members: &'a [Member],
    chip: f32,
    drawn: Option<f32>,
    glide: Option<(f32, f32, Option<Hsla>)>,
}

#[allow(clippy::too_many_arguments)]
fn group_active_span(
    c: &Chrome,
    id: &GroupId,
    chip: f32,
    collapsed: bool,
    members: &[Member],
    ctx: &StripCtx,
    measures: &Measures,
    now: std::time::Instant,
    still: bool,
) -> Option<(f32, f32)> {
    let expanded = !collapsed;
    let shown = members.iter().position(|m| m.holds(&ctx.active))?;
    let widths: Vec<f32> = members
        .iter()
        .map(|m| member_width(m, ctx.widths, &ctx.active, measures))
        .collect();
    let layout = group_layout(chip, &widths, expanded, Some(shown));
    let (open, _) = crate::sidebar::strip_motion::with(&c.window.id, |m| {
        m.group(&format!("group:{id}"), expanded, layout.width, now, still)
    });
    let offsets = group_layout(chip, &widths, true, Some(shown)).offsets;
    let member = &members[shown];
    let key = match member {
        Member::Tab(id) => id.to_string(),
        Member::Split { id, .. } => id.clone(),
        Member::Folder { id, .. } => id.to_string(),
    };
    let placed_offset = crate::sidebar::strip_motion::with(&c.window.id, |m| {
        m.placed
            .get(&format!("group:{id}"))
            .and_then(|p| p.get(&key))
            .map(|&(_, offset)| offset)
    });
    let offset = if !expanded {
        placed_offset.unwrap_or_else(|| offsets.get(shown).copied().unwrap_or(0.0))
    } else {
        offsets.get(shown).copied().unwrap_or(0.0)
    };
    let left = chip + MEMBERS_INSET + offset * open;
    match member {
        Member::Tab(tab) if !expanded => Some((left, ctx.width_of(tab))),
        Member::Folder { id: folder_id, .. } => Some((
            left + folder_chip_width(c, folder_id) + MEMBERS_INSET,
            ctx.width_of(&ctx.active),
        )),
        _ => Some((left, widths.get(shown).copied().unwrap_or(0.0))),
    }
}

fn group_target_width(
    chip: f32,
    collapsed: bool,
    members: &[Member],
    ctx: &StripCtx,
    measures: &Measures,
) -> f32 {
    let shown = members.iter().position(|m| m.holds(&ctx.active));
    let widths: Vec<f32> = members
        .iter()
        .map(|m| member_width(m, ctx.widths, &ctx.active, measures))
        .collect();
    group_layout(chip, &widths, !collapsed, shown).width
}

pub fn snapped_widths(widths: &[f32]) -> Vec<f32> {
    let snap = |v: f32| (v * 2.0).round() / 2.0;
    let mut sum = 0.0;
    widths
        .iter()
        .map(|w| {
            let start = snap(sum);
            sum += w;
            snap(sum) - start
        })
        .collect()
}

fn strip_group(c: &Chrome, g: GroupView, ctx: &StripCtx, measures: &Measures) -> AnyElement {
    let p = *c.p;
    let id = g.id;
    let chip = g.chip;
    let members = g.members;
    let (tint, bare) = group_tint(c, id);
    let expanded = !g.collapsed;
    let shown = members.iter().position(|m| m.holds(&ctx.active));
    let widths: Vec<f32> = members
        .iter()
        .map(|m| member_width(m, ctx.widths, &ctx.active, measures))
        .collect();
    let layout = group_layout(chip, &widths, expanded, shown);
    let now = crate::sidebar::motion_clock::now();
    let (open, width) = crate::sidebar::strip_motion::with(&c.window.id, |m| {
        m.group(
            &format!("group:{id}"),
            expanded,
            layout.width,
            now,
            strip_still(),
        )
    });
    let width = g.drawn.unwrap_or(width);
    let moving = (open - if expanded { 1.0 } else { 0.0 }).abs() > 1e-3
        || (width - layout.width).abs() > 0.25;
    let tuck = (!expanded && shown.is_some())
        .then(|| tuck_target(c, id))
        .flatten();
    let rest = tint.map_or(
        if bare {
            gpui::transparent_black()
        } else {
            p.pinned_resting
        },
        |t| t.opacity(GROUP_TRAY_ALPHA),
    );
    let hover = tint.map_or(
        Hsla {
            a: (p.pinned_resting.a + 0.02).min(1.0),
            ..p.pinned_resting
        },
        |t| t.opacity(GROUP_TRAY_HOVER_ALPHA),
    );
    let divider = if p.dark {
        gpui::white().opacity(0.16)
    } else {
        gpui::black().opacity(0.12)
    };
    let fill_group = SharedString::from(format!("strip-group-chip:{id}"));
    let name = group_name(c, id);
    let natural = measured(&name, 12.0);
    let name_width = natural.map_or(0.0, |n| n.min(GROUP_TITLE_MAX) + GROUP_NAME_INSET * 2.0);
    let toggle_emit = c.emit.clone();
    let toggle_id = id.clone();
    let menu_emit = c.emit.clone();
    let menu_id = id.clone();
    let offsets = group_layout(chip, &widths, true, shown).offsets;
    let member_key = |m: &Member| match m {
        Member::Tab(id) => id.to_string(),
        Member::Split { id, .. } => id.clone(),
        Member::Folder { id, .. } => id.to_string(),
    };
    let placed: HashMap<String, (f32, f32)> =
        crate::sidebar::strip_motion::with(&c.window.id, |m| {
            let key = format!("group:{id}");
            if expanded {
                m.placed.insert(
                    key.clone(),
                    members
                        .iter()
                        .enumerate()
                        .map(|(i, member)| {
                            (
                                member_key(member),
                                (
                                    widths.get(i).copied().unwrap_or(0.0),
                                    offsets.get(i).copied().unwrap_or(0.0),
                                ),
                            )
                        })
                        .collect(),
                );
            }
            m.placed.get(&key).cloned().unwrap_or_default()
        });
    let place_of = |i: usize, m: &Member| {
        let now = (
            widths.get(i).copied().unwrap_or(0.0),
            offsets.get(i).copied().unwrap_or(0.0),
        );
        match placed.get(&member_key(m)).filter(|_| !expanded) {
            Some(&(width, offset)) if Some(i) != shown => (width, offset),
            Some(&(_, offset)) => (now.0, offset),
            None => now,
        }
    };
    let revealed = expanded || open > 1e-3;
    let start = chip + MEMBERS_INSET;
    let tail = width - (TAIL_EXPANDED - 2.25);
    let shown_offset = shown.map_or(0.0, |i| place_of(i, &members[i]).1);
    let shown_edge = width + shown_offset - TAIL_COLLAPSED;
    let shown_members: Vec<AnyElement> = members
        .iter()
        .enumerate()
        .filter(|(i, m)| {
            expanded || Some(*i) == shown || (moving && placed.contains_key(&member_key(m)))
        })
        .filter_map(|(i, m)| {
            let (member_width, offset) = place_of(i, m);
            let left = if Some(i) == shown {
                start + offset * open
            } else {
                start + offset
            };
            let clip = if Some(i) != shown {
                moving.then_some(tail)
            } else {
                (moving && !revealed).then_some(shown_edge)
            };
            let el = match (m, tuck.as_ref()) {
                (Member::Tab(tab), Some(target)) if !expanded && Some(i) == shown => c
                    .state
                    .tab(tab.as_str())
                    .map(|t| tab_chip_tucked(c, t, ctx.width_of(tab), Some(target.clone()))),
                (Member::Tab(tab), _) if Some(i) != shown => c
                    .state
                    .tab(tab.as_str())
                    .map(|t| tab_chip(c, t, member_width)),
                _ => member(c, m, ctx),
            }?;
            let key = member_key(m);
            Some(
                div()
                    .absolute()
                    .top_0()
                    .left(px(left))
                    .when_some(clip, |this, edge| {
                        let visible = (edge - (start + offset)).clamp(0.0, member_width);
                        this.debug_selector(move || format!("strip-member-clip:{key}"))
                            .w(px(visible))
                            .h(px(STRIP_HEIGHT))
                            .overflow_hidden()
                    })
                    .child(el)
                    .into_any_element(),
            )
        })
        .collect();
    div()
        .flex_none()
        .relative()
        .ml(px(GROUP_MARGIN_LEFT))
        .mr(px(GROUP_MARGIN_RIGHT))
        .w(px(width))
        .h(px(STRIP_HEIGHT))
        .when(moving, |this| this.overflow_hidden())
        .child(
            div()
                .debug_selector({
                    let id = id.clone();
                    move || format!("strip-group-fill:{id}")
                })
                .absolute()
                .left_0()
                .top(px(ITEM_TOP))
                .w(px(width))
                .h(px(ITEM_HEIGHT))
                .rounded(px(tab_radius()))
                .border(px(CHIP_HAIRLINE))
                .border_color(if bare {
                    gpui::transparent_black()
                } else {
                    p.pinned_resting_stroke
                })
                .bg(rest)
                .group_hover(fill_group.clone(), move |s| s.bg(hover)),
        )
        .when(open > 0.0 && !members.is_empty(), |this| {
            this.child(
                div()
                    .absolute()
                    .opacity(open)
                    .left(px(chip + 0.75))
                    .top(px(MID - 7.5))
                    .w(px(0.5))
                    .h(px(15.))
                    .bg(divider),
            )
            .child(
                div()
                    .absolute()
                    .opacity(open)
                    .left(px(width - TAIL_EXPANDED + 2.25))
                    .top(px(ITEM_TOP))
                    .h(px(ITEM_HEIGHT))
                    .flex()
                    .items_center()
                    .child(div().w(px(0.5)).h(px(GROUP_DIVIDER_LENGTH)).bg(divider))
                    .when_some(group_close(c, id), |this, (symbol, tip, msg)| {
                        let (hover, pressed) = (p.tab_hover, p.tab_pressed);
                        this.child(
                            div()
                                .id(SharedString::from(format!("strip-group-close:{id}")))
                                .debug_selector(|| "strip-group-close".into())
                                .size(px(24.))
                                .rounded(px(6.))
                                .flex()
                                .items_center()
                                .justify_center()
                                .hover(move |s| s.bg(hover))
                                .active(move |s| s.bg(pressed))
                                .tooltip(tooltip(tip.into(), c.p))
                                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                .on_click(c.emit.click(msg))
                                .child(
                                    crate::primitives::icons::symbol_icon(
                                        symbol,
                                        Icon::XMark,
                                        9.,
                                        p.icon,
                                    )
                                    .weight(crate::icon_picker::symbols::SymbolWeight::Semibold),
                                ),
                        )
                    }),
            )
        })
        .when_some(g.glide, |this, (x, glide_w, band)| {
            this.child(
                div()
                    .id("strip-active-indicator")
                    .debug_selector(|| "strip-active-indicator".into())
                    .absolute()
                    .left(px(x))
                    .top_0()
                    .w(px(glide_w))
                    .h(px(STRIP_HEIGHT))
                    .child(selected_shape(
                        &c.surface(),
                        glide_w,
                        band,
                        active_container_wash(c),
                    )),
            )
        })
        .children(shown_members)
        .child(
            div()
                .id(SharedString::from(format!("strip-group:{id}")))
                .debug_selector({
                    let id = id.clone();
                    move || format!("strip-group:{id}")
                })
                .on_drop(group_drop(c, id))
                .group(fill_group)
                .absolute()
                .left_0()
                .top(px(ITEM_TOP))
                .w(px(chip))
                .h(px(ITEM_HEIGHT))
                .pl(px(GROUP_CHIP_PAD_LEFT))
                .pr(px(GROUP_CHIP_PAD_RIGHT))
                .flex()
                .items_center()
                .tooltip(tooltip(
                    if expanded {
                        "Collapse Group"
                    } else {
                        "Expand Group"
                    }
                    .into(),
                    c.p,
                ))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(move |_, window, cx| {
                    ardia_telemetry::counts::count("tab_strip_group_toggles");
                    toggle_emit.send(
                        Msg::Store(Action::UpdateGroup {
                            group: toggle_id.clone(),
                            patch: GroupPatch {
                                collapsed: Some(expanded),
                                ..GroupPatch::default()
                            },
                        }),
                        window,
                        cx,
                    )
                })
                .on_mouse_down(MouseButton::Right, move |event, window, cx| {
                    cx.stop_propagation();
                    menu_emit.send(
                        Msg::Menu(Some((MenuTarget::Group(menu_id.clone()), event.position))),
                        window,
                        cx,
                    )
                })
                .child(strip_group_icon(c, id, expanded, tint))
                .child(
                    div()
                        .ml(px(GROUP_TITLE_GAP - GROUP_NAME_INSET))
                        .w(px(name_width))
                        .px(px(GROUP_NAME_INSET))
                        .text_size(px(crate::primitives::tokens::type_size::small()))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(if shown.is_some() { p.text } else { p.text_tab })
                        .truncate()
                        .child(SharedString::from(name)),
                )
                .when_some(
                    crate::sidebar::strip_drag::into_group_preview(
                        &c.window.id,
                        id,
                        crate::sidebar::motion_clock::now(),
                    ),
                    |this, (shown_ring, _)| {
                        let tokens = crate::sidebar::row_look::tokens_of(c);
                        let (alpha, y, blur) = crate::sidebar::tab_row::GROUP_LIFT;
                        this.child(
                            div()
                                .absolute()
                                .inset_0()
                                .debug_selector(|| "strip-into-group-ring".into())
                                .rounded(px(tab_radius()))
                                .border(px(crate::sidebar::tab_row::GROUP_RING_WIDTH))
                                .border_color(tokens.drop_mark)
                                .bg(tokens.folder_drop_fill)
                                .shadow(vec![crate::primitives::controls::shadow(
                                    gpui::Hsla::black().opacity(alpha),
                                    y,
                                    blur,
                                )])
                                .opacity(shown_ring),
                        )
                    },
                ),
        )
        .into_any_element()
}

pub const PINNED_RING_STROKE: f32 = 2.0;

pub fn strip_ring_width(setting: ardia_state::settings::SelectedTopApp) -> f32 {
    match setting {
        ardia_state::settings::SelectedTopApp::Fill => 0.0,
        _ => PINNED_RING_STROKE,
    }
}

fn strip_glass_ring(c: &Chrome, tab: &Tab, outline: bool) -> Vec<AnyElement> {
    use crate::sidebar::pinned_grid::{
        glass_ring, glass_selection, icon_theme, selected_tile_look, sized_glass_hue, top_app_look,
    };
    let setting = c.state.settings.shown_selected_top_app();
    let theme = icon_theme(c, tab);
    let look = glass_ring(
        glass_selection(top_app_look(
            selected_tile_look(theme, c.look),
            setting,
            c.p,
        )),
        theme,
    );
    let radius = pinned_face_radius();
    let width = PINNED_CELL - PINNED_FACE_INSET * 2.0;
    let height = ITEM_HEIGHT - 1.0 - PINNED_FACE_INSET * 2.0;
    let stroke = strip_ring_width(setting);
    let mut out = Vec::new();
    if !outline {
        out.push(sized_glass_hue(theme, width, height, radius, c.p.dark));
    }
    if let Some((color, _)) = look.ring.filter(|_| stroke > 0.0) {
        out.push(
            div()
                .absolute()
                .inset_0()
                .rounded(px(radius))
                .continuous_corners()
                .border(px(stroke))
                .border_color(color)
                .into_any_element(),
        );
    }
    out
}

pub fn dock_face_glass(active: bool, outline: bool) -> GlassStates {
    match (active, outline) {
        (true, false) => GlassStates {
            rest: Some(GlassState::Active),
            lit: GlassState::Active,
            pressed: Some(GlassState::Pressed),
        },
        (true, true) => GlassStates::TILE,
        (false, _) => GlassStates::ROW,
    }
}

pub fn dock_letter_size() -> f32 {
    crate::primitives::tokens::type_size::small()
}

fn dock_face_glyph(c: &Chrome, tab: &Tab, active: bool) -> AnyElement {
    if !crate::sidebar::tile_letters::shows_tile_letters(c.state, tab) {
        let favicon = c.tile_favicon(tab);
        let lift = row_look::favicon_lift(c.look, &favicon);
        let id = tab.id.clone();
        return div()
            .debug_selector(move || format!("strip-pin-icon:{id}"))
            .flex_none()
            .relative()
            .children(row_look::favicon_chip(&lift, FAVICON))
            .child(render_favicon(&favicon, FAVICON, c.p))
            .into_any_element();
    }
    let tokens = crate::sidebar::row_look::tokens_of(c);
    let alpha = if active {
        tokens.quiet_active_text
    } else {
        tokens.quiet_text
    };
    let id = tab.id.clone();
    div()
        .debug_selector(move || format!("strip-pin-letters:{id}"))
        .text_size(px(dock_letter_size()))
        .font_weight(FontWeight::MEDIUM)
        .text_color(c.p.text_tab.opacity(alpha))
        .child(crate::sidebar::tile_letters::tab_letters_face(tab))
        .into_any_element()
}

fn dock_face_unread(c: &Chrome, tab: &Tab) -> Option<AnyElement> {
    let active_unread = c
        .state
        .settings
        .show_top_app_badges
        .then(|| ardia_state::unread::tab_unread(&c.state.settings, tab))
        .flatten();
    let active = active_unread.is_some();
    let frame =
        crate::sidebar::tab_badge_motion::unread(c.window.id.as_str(), &tab.id, active_unread);
    if !frame.visible() {
        return None;
    }
    let unread = frame.unread.as_ref()?;
    let id = tab.id.clone();
    Some(
        div()
            .when(active, |this| {
                this.debug_selector(move || format!("strip-pin-unread:{id}"))
            })
            .absolute()
            .inset_0()
            .child(
                crate::primitives::unread::tile_unread(unread, c.p.dark)
                    .opacity(frame.presence)
                    .scale(frame.scale()),
            )
            .when(frame.moving, |this| {
                this.child(crate::sidebar::tab_row::frame_pump())
            })
            .into_any_element(),
    )
}

fn dock_face_speaker(
    c: &Chrome,
    tab: &Tab,
    capture: crate::sidebar::tab_badge_motion::CaptureFrame,
) -> Option<AnyElement> {
    let mute = ardia_state::mute::mute_state(c.state, tab);
    if capture.visible() {
        crate::sidebar::tab_badge_motion::speaker_held(
            c.window.id.as_str(),
            &tab.id,
            mute.is_some(),
        );
        return None;
    }
    let sound = tab.live.audible || mute.is_some();
    let frame = crate::sidebar::tab_badge_motion::speaker(
        c.window.id.as_str(),
        &tab.id,
        sound,
        mute.is_some(),
    );
    frame
        .visible()
        .then(|| favicon_speaker_badge(c, tab, "strip-pin-mute", frame, sound))
}

fn pinned_dock(c: &Chrome, ids: &[TabId]) -> AnyElement {
    let p = *c.p;
    let glass = c.look.glass;
    let outline =
        c.state.settings.shown_selected_top_app() == ardia_state::settings::SelectedTopApp::Outline;
    let width = dock_width(ids.len());
    let all_cells = dock_cells(c, ids);
    div()
        .flex_none()
        .mt(px(ITEM_TOP))
        .mr(px(DOCK_GAP - GAP))
        .w(px(width))
        .h(px(ITEM_HEIGHT))
        .rounded(px(tab_radius()))
        .map(|this| {
            if glass {
                this.relative()
                    .child(control_glass(c.look, tab_radius(), GlassState::Rest))
            } else {
                this.bg(p.pinned_resting)
                    .border(px(CHIP_HAIRLINE))
                    .border_color(p.pinned_resting_stroke)
            }
        })
        .flex()
        .items_center()
        .gap(px(PINNED_SPACING))
        .on_drag_move(dock_moved::<TabDrag>(c))
        .on_drag_move(dock_moved::<FolderCellDrag>(c))
        .on_drop({
            let window = c.window.id.as_str().to_owned();
            let emit = c.emit.clone();
            move |_: &TabDrag, w, cx| {
                dock_commit(&window, &emit, w, cx);
            }
        })
        .on_drop({
            let window = c.window.id.as_str().to_owned();
            let emit = c.emit.clone();
            move |_: &FolderCellDrag, w, cx| {
                dock_commit(&window, &emit, w, cx);
            }
        })
        .when(
            crate::sidebar::dock_drag::moving(
                c.window.id.as_str(),
                crate::sidebar::motion_clock::now(),
            ),
            |this| this.child(crate::sidebar::tab_row::frame_pump()),
        )
        .children(ids.iter().enumerate().filter_map(|(index, id)| {
            let tab = c.state.tab(id.as_str())?;
            let (offset, lifted, _) = crate::sidebar::dock_drag::cell_offset(
                c.window.id.as_str(),
                index,
                id,
                crate::sidebar::motion_clock::now(),
            );
            let cells = all_cells.clone();
            if let Some(ardia_state::model::TabPin::Tile {
                folder: Some(folder),
            }) = &tab.pin
            {
                return Some(dock_slot(
                    dock_folder_cell(c, folder, index, cells),
                    offset,
                    lifted,
                ));
            }
            let active = c.is_active(id);
            let capture = crate::media::tab_badges::capture_frame(c, tab);
            let face = div()
                .id(row_id("strip-pin", id.as_str()))
                .debug_selector({
                    let id = id.clone();
                    move || format!("strip-pin:{id}")
                })
                .absolute()
                .left(px(PINNED_FACE_INSET))
                .top(px(PINNED_FACE_INSET))
                .w(px(PINNED_CELL - PINNED_FACE_INSET * 2.0))
                .h(px(ITEM_HEIGHT - 1.0 - PINNED_FACE_INSET * 2.0))
                .rounded(px(pinned_face_radius()))
                .continuous_corners()
                .flex()
                .items_center()
                .justify_center()
                .when(glass, |this| {
                    this.group(GLASS_CONTROL_GROUP).child(stateful_glass(
                        c.look,
                        pinned_face_radius(),
                        dock_face_glass(active, outline),
                        GlassBacking::Native,
                    ))
                })
                .when(glass && active, |this| {
                    this.children(strip_glass_ring(c, tab, outline))
                })
                .when(!glass && active, |this| this.bg(p.pinned_selected_fill))
                .when(!glass && !active, |this| {
                    this.hover(move |s| s.bg(p.tab_hover))
                        .active(move |s| s.bg(p.tab_pressed))
                })
                .child(
                    div()
                        .relative()
                        .flex_none()
                        .flex()
                        .items_center()
                        .justify_center()
                        .min_w(px(FAVICON))
                        .min_h(px(FAVICON))
                        .child(crate::media::tab_badges::with_capture_frame(
                            c,
                            tab,
                            FAVICON,
                            dock_face_glyph(c, tab, active),
                            capture,
                        ))
                        .children(dock_face_speaker(c, tab, capture)),
                )
                .when(
                    crate::sidebar::tile_letters::open_tab(c.window.id.as_str()).as_ref()
                        == Some(id),
                    |this| {
                        this.child(crate::sidebar::tile_letters::anchor_probe(
                            c.window.id.as_str(),
                            id,
                        ))
                    },
                )
                .when(c.host.agent_holds(id), |this| {
                    this.child(crate::sidebar::tab_row::agent_mark(
                        c,
                        id,
                        pinned_face_radius(),
                    ))
                });
            let face =
                press_handlers_in(c, tab, face, Some((index, cells))).on_drop(folder_cell_drop(c));
            Some(dock_slot(
                div()
                    .flex_none()
                    .relative()
                    .w(px(PINNED_CELL))
                    .h(px(ITEM_HEIGHT - 1.0))
                    .child(face)
                    .children(dock_face_unread(c, tab))
                    .into_any_element(),
                offset,
                lifted,
            ))
        }))
        .into_any_element()
}

fn dock_cells(c: &Chrome, ids: &[TabId]) -> Vec<Vec<TabId>> {
    ids.iter()
        .map(
            |id| match c.state.tab(id.as_str()).and_then(|t| t.pin.as_ref()) {
                Some(ardia_state::model::TabPin::Tile {
                    folder: Some(folder),
                }) => folder_members(c, &folder.id)
                    .iter()
                    .map(|t| t.id.clone())
                    .collect(),
                _ => vec![id.clone()],
            },
        )
        .collect()
}

fn dock_slot(cell: AnyElement, offset: f32, lifted: bool) -> AnyElement {
    div()
        .flex_none()
        .relative()
        .left(px(offset))
        .when(lifted, |this| this.opacity(0.))
        .child(cell)
        .into_any_element()
}

fn dock_moved<T: 'static>(
    c: &Chrome,
) -> impl Fn(&gpui::DragMoveEvent<T>, &mut gpui::Window, &mut gpui::App) + 'static {
    let window = c.window.id.as_str().to_owned();
    move |event, w, _| {
        let (x, y) = crate::scale::logical_point(event.event.position);
        if crate::sidebar::dock_drag::moved(&window, x, y, crate::sidebar::motion_clock::now()) {
            w.refresh();
        }
    }
}

pub fn dock_commit(
    window: &str,
    emit: &crate::msg::Emit,
    w: &mut gpui::Window,
    cx: &mut gpui::App,
) -> bool {
    if !crate::sidebar::dock_drag::active(window) {
        return false;
    }
    let Some((moving, before)) =
        crate::sidebar::dock_drag::release(window, crate::sidebar::motion_clock::now())
    else {
        return false;
    };
    let msgs: Vec<Msg> = match before {
        Some(before) => folder_cell_moves(&moving, &before),
        None => moving
            .iter()
            .map(|tab| Msg::DropTab {
                tab: tab.clone(),
                before: None,
                group: None,
                pin: Some(true),
            })
            .collect(),
    };
    for msg in msgs {
        emit.send(msg, w, cx);
    }
    w.refresh();
    true
}

pub struct DockGhost {
    window: String,
    window_id: WindowId,
    inner: Option<gpui::AnyView>,
}

impl Render for DockGhost {
    fn render(
        &mut self,
        window: &mut gpui::Window,
        _: &mut gpui::Context<Self>,
    ) -> impl IntoElement {
        let hidden = crate::sidebar::dock_drag::ghost_hidden(&self.window);
        if crate::sidebar::dock_drag::active(&self.window) {
            window.request_animation_frame();
        }
        div().when(!hidden, |this| this.children(self.inner.clone()))
    }
}

impl Drop for DockGhost {
    fn drop(&mut self) {
        crate::sidebar::dock_drag::cancel(&self.window);
        crate::sidebar::strip_drag::cancel_local(&self.window_id);
    }
}

pub const STRIP_MOSAIC_CELL: f32 = 7.0;
pub const STRIP_MOSAIC_GAP: f32 = 2.0;
pub const STRIP_MOSAIC_PAD: f32 = 2.0;

pub fn folder_members(c: &Chrome, folder: &str) -> Vec<Arc<Tab>> {
    c.state
        .view_tabs(c.window.id.as_str(), None)
        .into_iter()
        .filter(|t| {
            matches!(&t.pin, Some(ardia_state::model::TabPin::Tile { folder: Some(f) }) if f.id == folder)
        })
        .cloned()
        .collect()
}

fn strip_mosaic(c: &Chrome, members: &[Arc<Tab>]) -> AnyElement {
    let side = STRIP_MOSAIC_PAD * 2.0 + STRIP_MOSAIC_CELL * 2.0 + STRIP_MOSAIC_GAP;
    div()
        .w(px(side))
        .h(px(side))
        .p(px(STRIP_MOSAIC_PAD))
        .flex()
        .flex_wrap()
        .content_center()
        .justify_center()
        .gap(px(STRIP_MOSAIC_GAP))
        .children(members.iter().take(4).map(|tab| {
            div()
                .flex_none()
                .size(px(STRIP_MOSAIC_CELL))
                .child(render_favicon(&c.tile_favicon(tab), STRIP_MOSAIC_CELL, c.p))
        }))
        .into_any_element()
}

#[derive(Clone)]
pub struct FolderCellDrag {
    pub members: Vec<TabId>,
    pub favicons: Vec<crate::primitives::favicon::Favicon>,
    pub p: crate::look::Palette,
}

impl Render for FolderCellDrag {
    fn render(&mut self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        let p = self.p;
        div()
            .w(px(PINNED_CELL - PINNED_FACE_INSET * 2.0))
            .h(px(ITEM_HEIGHT - 1.0 - PINNED_FACE_INSET * 2.0))
            .rounded(px(pinned_face_radius()))
            .continuous_corners()
            .bg(p.tab_hover)
            .flex()
            .items_center()
            .justify_center()
            .child(mosaic_of(&self.favicons, &p))
    }
}

pub fn folder_cell_moves(members: &[TabId], before: &TabId) -> Vec<Msg> {
    if members.contains(before) {
        return Vec::new();
    }
    members
        .iter()
        .map(|tab| Msg::DropTab {
            tab: tab.clone(),
            before: Some(before.clone()),
            group: None,
            pin: Some(true),
        })
        .collect()
}

fn folder_cell_drop(
    c: &Chrome,
) -> impl Fn(&FolderCellDrag, &mut gpui::Window, &mut gpui::App) + 'static {
    let emit = c.emit.clone();
    let key = c.window.id.as_str().to_owned();
    move |_, window, cx| {
        dock_commit(&key, &emit, window, cx);
    }
}

fn mosaic_of(
    favicons: &[crate::primitives::favicon::Favicon],
    p: &crate::look::Palette,
) -> AnyElement {
    let side = STRIP_MOSAIC_PAD * 2.0 + STRIP_MOSAIC_CELL * 2.0 + STRIP_MOSAIC_GAP;
    div()
        .w(px(side))
        .h(px(side))
        .p(px(STRIP_MOSAIC_PAD))
        .flex()
        .flex_wrap()
        .content_center()
        .justify_center()
        .gap(px(STRIP_MOSAIC_GAP))
        .children(favicons.iter().take(4).map(|favicon| {
            div()
                .flex_none()
                .size(px(STRIP_MOSAIC_CELL))
                .child(render_favicon(favicon, STRIP_MOSAIC_CELL, p))
        }))
        .into_any_element()
}

fn dock_folder_cell(
    c: &Chrome,
    folder: &ardia_state::model::TileFolder,
    index: usize,
    cells: Vec<Vec<TabId>>,
) -> AnyElement {
    let p = *c.p;
    let drag_payload_cell = FolderCellDrag {
        members: folder_members(c, &folder.id)
            .iter()
            .map(|t| t.id.clone())
            .collect(),
        favicons: folder_members(c, &folder.id)
            .iter()
            .map(|t| c.tile_favicon(t))
            .collect(),
        p,
    };
    let window_key = c.window.id.as_str().to_owned();
    let glass = c.look.glass;
    let members = folder_members(c, &folder.id);
    let label = crate::sidebar::folders::folder_label(folder);
    let group = SharedString::from(format!("strip-dock-folder:{}", folder.id));
    let click_emit = c.emit.clone();
    let menu_emit = c.emit.clone();
    let click_folder = folder.id.clone();
    let menu_folder = folder.id.clone();
    let face = div()
        .id(SharedString::from(format!(
            "strip-dock-folder-face:{}",
            folder.id
        )))
        .debug_selector(|| "strip-dock-folder".into())
        .group(group.clone())
        .absolute()
        .left(px(PINNED_FACE_INSET))
        .top(px(PINNED_FACE_INSET))
        .w(px(PINNED_CELL - PINNED_FACE_INSET * 2.0))
        .h(px(ITEM_HEIGHT - 1.0 - PINNED_FACE_INSET * 2.0))
        .rounded(px(pinned_face_radius()))
        .continuous_corners()
        .flex()
        .items_center()
        .justify_center()
        .when(glass, |this| {
            this.child(crate::primitives::glass_states::stateful_glass_in(
                group.clone(),
                c.look,
                pinned_face_radius(),
                GlassStates::ROW,
                GlassBacking::Native,
            ))
        })
        .when(!glass, |this| {
            this.hover(move |s| s.bg(p.tab_hover))
                .active(move |s| s.bg(p.tab_pressed))
        })
        .tooltip(tooltip(format!("{label}\nShow Folder").into(), c.p))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_click(move |event, window, cx| {
            click_emit.send(
                Msg::Menu(Some((
                    MenuTarget::TileFolder(click_folder.clone()),
                    event.position(),
                ))),
                window,
                cx,
            );
        })
        .on_mouse_down(MouseButton::Right, move |event, window, cx| {
            cx.stop_propagation();
            menu_emit.send(
                Msg::Menu(Some((
                    MenuTarget::TileFolderActions(menu_folder.clone()),
                    event.position,
                ))),
                window,
                cx,
            );
        })
        .on_drag(drag_payload_cell, move |_, _, window, cx| {
            let (x, _) = crate::scale::logical_point(window.mouse_position());
            crate::sidebar::dock_drag::begin(&window_key, index, cells.clone(), true, x);
            let window = window_key.clone();
            let window_id = WindowId::new(window.as_str());
            cx.new(|_| DockGhost {
                window,
                window_id,
                inner: None,
            })
        })
        .on_drop(folder_cell_drop(c))
        .child(div().relative().child(strip_mosaic(c, &members)));
    div()
        .flex_none()
        .relative()
        .w(px(PINNED_CELL))
        .h(px(ITEM_HEIGHT - 1.0))
        .child(face)
        .into_any_element()
}

fn new_tab_buttons(c: &Chrome, count: Option<AnyElement>) -> AnyElement {
    let p = *c.p;
    let hint = crate::keybindings::hint(c.state, "newTab");
    let tip = format!(
        "{} — ⌥-click to open in Split View",
        crate::content::find_bar::with_shortcut("New Tab", hint)
    );
    let open_emit = c.emit.clone();
    let window = c.window.id.clone();
    let menu = |emit: crate::msg::Emit| {
        move |event: &gpui::MouseDownEvent, window: &mut gpui::Window, cx: &mut gpui::App| {
            cx.stop_propagation();
            ardia_telemetry::counts::count("tab_strip_menu_opens");
            emit.send(
                Msg::Menu(Some((MenuTarget::NewTab, event.position))),
                window,
                cx,
            )
        }
    };
    let overflow_emit = c.emit.clone();
    let show_tab_menu_button = c.state.settings.show_tab_menu_button;
    div()
        .id("strip-new-tab-row")
        .flex_none()
        .mt(px(ITEM_TOP))
        .flex()
        .child(
            div()
                .id("strip-new-tab")
                .debug_selector(|| "strip-new-tab".into())
                .on_mouse_down(MouseButton::Right, menu(c.emit.clone()))
                .child(
                    IconButton::new("strip-new-tab-button", Icon::Plus, c.p)
                        .square(ITEM_HEIGHT, tab_radius())
                        .glyph(NEW_TAB_ICON)
                        .color(p.text_secondary)
                        .fills(p.tab_hover, p.tab_pressed)
                        .tooltip(tip, c.p)
                        .on_click(move |event, w, cx| {
                            let msg = if event.modifiers().alt {
                                Msg::Store(Action::OpenSplitPane {
                                    window: window.clone(),
                                    side: ardia_state::splits::SplitSide::Right,
                                    url: None,
                                })
                            } else {
                                Msg::command("newTab")
                            };
                            open_emit.send(msg, w, cx);
                        }),
                ),
        )
        .children(count)
        .when(show_tab_menu_button, |this| {
            this.child(
                div()
                    .id("strip-overflow")
                    .ml(px(GAP))
                    .h(px(ITEM_HEIGHT))
                    .flex()
                    .items_center()
                    .on_mouse_down(MouseButton::Right, menu(c.emit.clone()))
                    .child(
                        IconButton::new("strip-overflow-button", Icon::ChevronDown, c.p)
                            .square(OVERFLOW_BOX, overflow_radius())
                            .glyph(OVERFLOW_GLYPH)
                            .color(p.text_tertiary)
                            .fills(p.tab_hover, p.tab_pressed)
                            .tooltip("Open and recently closed tabs", c.p)
                            .on_click(move |event, w, cx| {
                                ardia_telemetry::counts::count("tab_strip_overflow_opens");
                                overflow_emit.send(
                                    Msg::Menu(Some((MenuTarget::StripOverflow, event.position()))),
                                    w,
                                    cx,
                                )
                            }),
                    ),
            )
        })
        .into_any_element()
}

fn strip_wheel_along(delta: gpui::ScrollDelta) -> f32 {
    let (x, y) = match delta {
        gpui::ScrollDelta::Pixels(delta) => (f32::from(delta.x), f32::from(delta.y)),
        gpui::ScrollDelta::Lines(lines) => (lines.x, lines.y),
    };
    if x != 0.0 { x } else { y }
}

fn strip_scrolls_toward(strip: &ScrollHandle, dx: f32) -> bool {
    let at = f32::from(strip.offset().x);
    let end = -f32::from(strip.max_offset().x);
    (dx > 0.0 && at < -0.5) || (dx < 0.0 && at > end + 0.5)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RevealReason {
    Selected,
    LayoutMoved,
}

fn reveal_viewport(page_width: f32, new_tab_pinned: bool, pinned_room: f32) -> f32 {
    if new_tab_pinned {
        (page_width - pinned_room).max(0.0)
    } else {
        page_width
    }
}

fn reveal_reason(
    last: Option<&Revealed>,
    active: &TabId,
    span: Option<(f32, f32)>,
    viewport: f32,
    now: std::time::Instant,
) -> Option<RevealReason> {
    let moved = |a: f32, b: f32| (a - b).abs() >= 0.5;
    match last {
        Some(last) if &last.tab == active => {
            let span = span.unwrap_or_default();
            let changed = moved(last.span.0, span.0)
                || moved(last.span.1, span.1)
                || moved(last.viewport, viewport);
            let keeping = last.keep_until.is_some_and(|until| now < until);
            (changed && (last.shown || keeping)).then_some(RevealReason::LayoutMoved)
        }
        _ => Some(RevealReason::Selected),
    }
}

fn user_took_the_strip(window: &WindowId) {
    SCROLLS.with(|s| {
        let mut scrolls = s.borrow_mut();
        if let Some(revealed) = scrolls.get_mut(window).and_then(|entry| entry.1.as_mut()) {
            revealed.keep_until = None;
        }
    });
}

fn scroll_of(window: &WindowId) -> ScrollMemo {
    SCROLLS.with(|s| {
        s.borrow_mut()
            .entry(window.clone())
            .or_insert_with(|| (ScrollHandle::new(), None))
            .clone()
    })
}

pub fn strip_left(frame: crate::window::caption_buttons::WindowFrame, menu: bool) -> f32 {
    if !frame.full_screen {
        TRAFFIC_LIGHTS_WIDTH + LIGHTS_GAP
    } else if menu {
        full_screen_menu_right(frame) + LIGHTS_GAP
    } else {
        8.0
    }
}

pub fn full_screen_menu_right(frame: crate::window::caption_buttons::WindowFrame) -> f32 {
    use crate::window::caption_buttons::{caption_metrics_of, control_center, platform};
    control_center(ardia_theme::layout::lights::TOP_STRIP_CENTER, 0, frame)[0]
        + caption_metrics_of(platform()).button / 2.0
}

pub fn strip_right(controls: f32) -> f32 {
    84.0f32.max(controls + 8.0 + 6.0)
}

const NEW_TAB_SLOT: &str = "~new";

fn top_key(e: &Entry) -> Option<String> {
    match e {
        Entry::Dock(_) => None,
        Entry::Group { id, .. } => Some(format!("group:{id}")),
        Entry::Member(m) => m.tabs().first().map(|t| t.to_string()),
    }
}

fn ghost_chip(
    c: &Chrome,
    ghost: &crate::sidebar::strip_motion::Ghost,
    now: std::time::Instant,
) -> AnyElement {
    let opacity = ghost.opacity(now);
    div()
        .absolute()
        .left(px(ghost.x))
        .top(px(ITEM_TOP))
        .w(px(ghost.width))
        .h(px(ITEM_HEIGHT))
        .opacity(opacity)
        .scale(0.95 + 0.05 * opacity)
        .flex()
        .items_center()
        .pl(px(CHIP_PAD_LEFT))
        .pr(px(CHIP_PAD_RIGHT))
        .child(render_favicon(&ghost.favicon, FAVICON, c.p))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .ml(px(CHIP_LABEL_GAP))
                .child(fade_label(
                    SharedString::from(ghost.title.clone()),
                    c.p.text_tab,
                    12.,
                )),
        )
        .into_any_element()
}

fn incoming_gap(width: f32) -> AnyElement {
    div()
        .flex_none()
        .w(px(width))
        .h(px(STRIP_HEIGHT))
        .into_any_element()
}

fn bounds_probe(window: WindowId, order: std::sync::Arc<Vec<WindowId>>) -> AnyElement {
    canvas(
        move |_, w, _cx| {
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

pub struct StripFrame {
    pub origin: f32,
    pub width: f32,
    pub left: f32,
    pub right: f32,
    pub floating: bool,
}

fn strip_body(c: &Chrome, frame: StripFrame) -> AnyElement {
    FLOATING.with(|f| f.set(frame.floating));
    let body = strip_items(c, &frame);
    FLOATING.with(|f| f.set(false));
    let strip_bottom = if frame.floating {
        c.layout.resting_strip_peek().bottom()
    } else {
        STRIP_HEIGHT
    };
    div()
        .size_full()
        .relative()
        .child(body)
        .children(crate::sidebar::strip_hover::overlay(c, strip_bottom))
        .into_any_element()
}

pub(crate) fn slot_outer_span(entry: &Entry, slot: &Slot) -> (f32, f32) {
    match entry {
        Entry::Group { .. } => (
            slot.left - GROUP_MARGIN_LEFT,
            slot.left + slot.width + GROUP_MARGIN_RIGHT,
        ),
        _ => (slot.left, slot.left + slot.width),
    }
}

fn strip_items(c: &Chrome, frame: &StripFrame) -> AnyElement {
    let now = crate::sidebar::motion_clock::now();
    let window_id = c.window.id.as_str();
    let entries = strip_entries(c.state, window_id);
    let needs_set: HashSet<TabId> = title_needs(c.state, window_id).into_iter().collect();
    let mode = crate::sidebar::strip_modes::list_mode(c.state, window_id);
    let even = mode != ardia_state::settings::TabStripMode::Classic;
    let genius = mode == ardia_state::settings::TabStripMode::Genius;
    let active = c
        .active
        .map(|t| t.id.clone())
        .unwrap_or_else(|| TabId::new(""));
    let mut probes: Vec<(String, f32)> = Vec::new();
    for e in &entries {
        if let Entry::Group { id, members, .. } = e {
            probes.push((group_name(c, id), 12.0));
            for m in members {
                if let Member::Folder { id, .. } = m {
                    probes.push((group_name(c, id), 12.0));
                }
            }
        }
    }
    let group_chip = |id: &GroupId| {
        group_chip_width(
            group_chip_frame(),
            measured(&group_name(c, id), 12.0),
            GROUP_TITLE_MAX,
        )
    };
    let folder_chip = |id: &GroupId| folder_chip_width(c, id);
    let room_for_new_tab = new_tab_room(c.state.settings.show_tab_menu_button);
    let flare = if frame.floating { 0.0 } else { FLARE };
    let left = frame.left;
    let page_width = (frame.width - left - frame.right).max(0.0);
    let strip_ids: Vec<TabId> = entries
        .iter()
        .flat_map(|e| match e {
            Entry::Dock(_) => Vec::new(),
            Entry::Group { members, .. } => members.iter().flat_map(Member::tabs).collect(),
            Entry::Member(m) => m.tabs(),
        })
        .collect();
    let pointer_in = crate::sidebar::strip_motion::with(&c.window.id, |m| m.hovered);
    let folded: HashSet<TabId> = {
        let titled = |_: &TabId| true;
        let all_titled = Measures {
            group_chip: &group_chip,
            folder_chip: &folder_chip,
            needs_title: &titled,
            new_tab_room: room_for_new_tab,
        };
        let sleepers = || ardia_state::strip_mode::sleepers_by_idle(c.state, window_id);
        crate::sidebar::strip_modes::with(&c.window.id, |s| {
            let folded = s.folds(
                crate::sidebar::strip_modes::FoldInput {
                    genius,
                    hovered: pointer_in,
                    entries: &entries,
                    ids: &strip_ids,
                    page_width,
                    active: &active,
                },
                || {
                    crate::sidebar::strip_modes::folded_sleepers(
                        &entries,
                        &active,
                        page_width,
                        &all_titled,
                        &sleepers(),
                    )
                },
            );
            s.note_folds(folded.len());
            if genius {
                s.short_titles(c.state, window_id);
            } else {
                s.titles = None;
            }
            folded.into_iter().collect()
        })
    };
    let needs = |t: &TabId| {
        if even {
            !folded.contains(t)
        } else {
            needs_set.contains(t)
        }
    };
    let measures = Measures {
        group_chip: &group_chip,
        folder_chip: &folder_chip,
        needs_title: &needs,
        new_tab_room: room_for_new_tab,
    };
    let count: usize = entries
        .iter()
        .map(|e| match e {
            Entry::Dock(_) => 0,
            Entry::Group { members, .. } => members.iter().map(|m| m.tabs().len()).sum(),
            Entry::Member(m) => m.tabs().len(),
        })
        .sum();
    let (was_count, was_width, seeded) =
        crate::sidebar::strip_motion::with(&c.window.id, |m| (m.count, m.page_width, m.seeded));
    let held = crate::sidebar::strip_motion::with(&c.window.id, |m| m.hold(count));
    let fit = if even {
        crate::sidebar::strip_modes::EVEN_FIT
    } else {
        strip_fit(&entries, &active, page_width, &measures)
    };
    let layout = layout_strip(
        &entries,
        &active,
        page_width,
        &measures,
        fit,
        held.map(|h| h.widths),
    );
    let pinned = new_tab_pinned(
        layout.widths.chip,
        layout.tabs_end,
        page_width,
        layout.tabs_shrink,
        room_for_new_tab,
    );
    let compact = !even && layout.widths.chip <= COMPACT_CHIP && layout.tabs_shrink;
    crate::sidebar::strip_counts::note_shape(
        &c.window.id,
        crate::sidebar::strip_counts::StripShape {
            compact,
            readable: fit.compact_min > COMPACT_CHIP,
            overflowing: pinned,
            tabs: count,
            titled: if compact {
                strip_ids.iter().filter(|t| needs(t)).count()
            } else {
                0
            },
        },
    );
    let counted = even && pinned;
    let count_room = if counted {
        crate::sidebar::strip_modes::STRIP_COUNT_BOX + GAP
    } else {
        0.0
    };
    let ctx = StripCtx {
        active: active.clone(),
        widths: layout.widths,
        needs: &needs,
    };
    let dock = entries
        .iter()
        .find_map(|e| match e {
            Entry::Dock(ids) => Some(ids.len()),
            _ => None,
        })
        .unwrap_or(0);
    let (scroll, revealed) = scroll_of(&c.window.id);
    let scrolled = -crate::scale::points(scroll.offset().x);
    let max_scroll = crate::sidebar::strip_modes::max_scroll(&scroll);
    let home = crate::sidebar::strip_modes::with(&c.window.id, |s| {
        s.steer(
            c.state,
            window_id,
            &active,
            crate::sidebar::strip_modes::StripScroll {
                scrolled,
                clip: if scrolled < 0.5 { 0.0 } else { flare },
                max: max_scroll,
            },
            pointer_in,
        )
    });
    let span = layout
        .slots
        .iter()
        .find(|s| s.tabs.contains(&active))
        .map(|slot| {
            let whole = (dock_span(dock) + slot.left, slot.width);
            if slot.tabs.len() < 2 {
                return whole;
            }
            let slot_spans: Vec<crate::sidebar::strip_modes::SlotSpan> = layout
                .slots
                .iter()
                .map(|s| crate::sidebar::strip_modes::SlotSpan {
                    tabs: s.tabs.clone(),
                    left: dock_span(dock) + s.left,
                    width: s.width,
                })
                .collect();
            crate::sidebar::strip_modes::group_member_spans(
                &entries,
                &slot_spans,
                &active,
                layout.widths,
                &measures,
            )
            .get(&active)
            .copied()
            .unwrap_or(whole)
        });
    let viewport = reveal_viewport(page_width, pinned, room_for_new_tab + count_room);
    let pad = EDGE_FADE + GAP;
    let target = |from: f32| {
        span.and_then(|(x, w)| reveal_offset(x, w, from, viewport, pad))
            .map(|to| to.min(max_scroll))
            .filter(|to| (to - from).abs() >= 0.5)
    };
    let mut keep_until = None;
    let mut aimed = None;
    if let Some(x) = home {
        crate::sidebar::strip_modes::cancel_snap(&c.window.id);
        scroll.set_offset(point(px(-x), px(0.)));
    } else {
        let reason = reveal_reason(revealed.as_ref(), &active, span, viewport, now);
        keep_until = match reason {
            Some(RevealReason::Selected | RevealReason::LayoutMoved) => Some(now + KEEP_REVEALING),
            _ => revealed
                .as_ref()
                .and_then(|r| r.keep_until)
                .filter(|until| now < *until),
        };
        if keep_until.is_some()
            && let Some(to) = target(scrolled)
        {
            crate::sidebar::strip_modes::cancel_snap(&c.window.id);
            scroll.set_offset(point(px(-to), px(0.)));
            aimed = Some(to);
            if reason == Some(RevealReason::LayoutMoved) {
                ardia_telemetry::counts::count("strip_selected_kept_in_view");
            }
        }
    }
    let shown = target(aimed.unwrap_or(scrolled)).is_none();
    let revealing = keep_until.is_some()
        && span.is_some_and(|(x, w)| {
            reveal_offset(x, w, aimed.unwrap_or(scrolled), viewport, pad).is_some()
        });
    SCROLLS.with(|s| {
        if let Some(entry) = s.borrow_mut().get_mut(&c.window.id) {
            entry.1 = Some(Revealed {
                tab: active.clone(),
                span: span.unwrap_or_default(),
                viewport,
                shown,
                keep_until,
            });
        }
    });
    let rows: Vec<&Entry> = entries
        .iter()
        .filter(|e| !matches!(e, Entry::Dock(_)))
        .collect();
    let mut shots: Vec<crate::sidebar::strip_motion::Shot> = rows
        .iter()
        .zip(layout.slots.iter())
        .filter_map(|(e, slot)| {
            let key = top_key(e)?;
            let label = match e {
                Entry::Member(Member::Tab(id)) => c
                    .state
                    .tab(id.as_str())
                    .map(|t| (tab_title(t).to_string(), c.favicon(t))),
                _ => None,
            };
            let (shown, group) = match e {
                Entry::Group {
                    collapsed, members, ..
                } => (
                    if *collapsed {
                        Vec::new()
                    } else {
                        members.iter().flat_map(Member::tabs).collect()
                    },
                    true,
                ),
                _ => (slot.tabs.clone(), false),
            };
            Some(crate::sidebar::strip_motion::Shot {
                key,
                x: dock_span(dock) + slot.left,
                width: slot.width,
                label,
                tabs: slot.tabs.clone(),
                shown,
                group,
            })
        })
        .collect();
    let still = strip_still();
    let landed = crate::sidebar::strip_drag::take_landed(&c.window.id);
    let glide_widths = seeded
        && !still
        && landed.is_none()
        && held.is_none()
        && was_count == count
        && (was_width - page_width).abs() <= 0.5;
    let end = dock_span(dock) + layout.slots.last().map_or(0.0, |s| s.left + s.width);
    if !pinned {
        shots.push(crate::sidebar::strip_motion::Shot {
            key: NEW_TAB_SLOT.to_owned(),
            x: end + GAP,
            width: room_for_new_tab,
            label: None,
            tabs: Vec::new(),
            shown: Vec::new(),
            group: false,
        });
    }
    let (offsets, shown, ghosts, running, structural_running, hovered_now) =
        crate::sidebar::strip_motion::with(&c.window.id, |m| {
            let mut landed_shown: Vec<(String, f32)> = Vec::new();
            if let Some(landed) = &landed {
                for (key, delta) in &landed.offsets {
                    if let Some(&(base, width)) = m.drawn_bounds.get(key).or_else(|| m.xs.get(key))
                    {
                        let shown_x = base + *delta;
                        m.drawn_bounds.insert(key.clone(), (shown_x, width));
                        landed_shown.push((key.clone(), shown_x + m.offset(key, now)));
                    }
                }
            }
            let had_tabs = m.tabs.len();
            let tabs_changed = !std::sync::Arc::ptr_eq(&m.tabs, &c.state.tabs);
            m.advance(
                shots,
                &c.state.tabs,
                page_width,
                (scrolled, scrolled + page_width),
                now,
                still,
            );
            if tabs_changed && c.state.tabs.len() < had_tabs {
                crate::sidebar::tab_badge_motion::retain_tabs(c.window.id.as_str(), |id| {
                    c.state.tab(id.as_str()).is_some()
                });
            }
            if !still {
                for (key, shown_x) in landed_shown {
                    if !m.slides.contains_key(&key)
                        && let Some((new_x, _)) = m.xs.get(&key)
                        && (shown_x - *new_x).abs() >= 0.5
                    {
                        m.slides.insert(
                            key,
                            crate::sidebar::strip_motion::Slide {
                                from: shown_x - *new_x,
                                start: now,
                            },
                        );
                    }
                }
            }
            if let Some(dragged) = landed.as_ref().and_then(|l| l.dragged.as_ref()) {
                m.slides.remove(dragged);
            }
            m.remember(layout.widths, end);
            let offsets: HashMap<String, f32> = m
                .slides
                .keys()
                .map(|k| (k.clone(), m.offset(k, now)))
                .collect();
            let shown: HashMap<String, f32> = m
                .appears
                .keys()
                .map(|k| (k.clone(), m.shown(k, now)))
                .collect();
            (
                offsets,
                shown,
                m.ghosts.clone(),
                m.running(now),
                m.structural_running(now),
                m.hovered,
            )
        });
    let _ = hovered_now;
    let strip_slots: Vec<crate::sidebar::strip_drag::StripSlot> = rows
        .iter()
        .zip(layout.slots.iter())
        .filter_map(|(e, slot)| {
            let key = top_key(e)?;
            let kind = match e {
                Entry::Member(Member::Tab(id)) => {
                    crate::sidebar::strip_drag::SlotKind::Tab(id.clone())
                }
                Entry::Member(Member::Split { tabs, .. }) => {
                    let lead = tabs.first()?.clone();
                    let split = c.state.split_of(lead.as_str());
                    let full = split
                        .is_some_and(|s| s.tab_ids().len() >= ardia_state::splits::MAX_SPLIT_PANES);
                    let stacked = split.is_some_and(|s| {
                        s.orientation == ardia_state::model::Orientation::Vertical
                    });
                    crate::sidebar::strip_drag::SlotKind::Split {
                        lead,
                        panes: tabs.clone(),
                        full,
                        stacked,
                    }
                }
                Entry::Group { id, collapsed, .. } => crate::sidebar::strip_drag::SlotKind::Group {
                    id: id.clone(),
                    chip_width: group_chip(id),
                    collapsed: *collapsed,
                },
                _ => return None,
            };
            Some(crate::sidebar::strip_drag::StripSlot {
                key,
                left: slot.left,
                width: slot.width,
                tabs: slot.tabs.clone(),
                kind,
            })
        })
        .collect();
    let strip_bottom = if frame.floating {
        c.layout.resting_strip_peek().bottom()
    } else {
        STRIP_HEIGHT
    };
    crate::sidebar::strip_drag::note_strip(
        &c.window.id,
        crate::sidebar::strip_drag::StripSnapshot {
            origin_x: frame.origin + left + dock_span(dock) - scrolled,
            strip_bottom,
            hold_groups: c.state.settings.tab_hold == ardia_state::settings::TabHold::Group,
            reduced_motion: still,
            default_width: layout.widths.chip,
            slots: strip_slots,
        },
    );
    let local_hidden = crate::sidebar::strip_drag::local_hidden_slot(&c.window.id);
    let local_moving = crate::sidebar::strip_drag::local_moving(&c.window.id, now);
    let content = end + GAP + room_for_new_tab;
    let strength = crate::sidebar::strip_motion::edge_strength(scrolled, page_width, content);
    let clip_shown = if scrolled < 0.5 { 0.0 } else { flare };
    let items_right = if pinned {
        flare + room_for_new_tab + count_room
    } else {
        0.0
    };
    let spans: Vec<crate::sidebar::strip_modes::SlotSpan> = layout
        .slots
        .iter()
        .map(|s| crate::sidebar::strip_modes::SlotSpan {
            tabs: s.tabs.clone(),
            left: flare + dock_span(dock) + s.left,
            width: s.width,
        })
        .collect();
    let view = crate::sidebar::strip_modes::StripView {
        left: scrolled + clip_shown,
        right: scrolled + page_width + flare * 2.0 - items_right,
    };
    let members = if even {
        crate::sidebar::strip_modes::group_member_spans(
            &entries,
            &spans,
            &active,
            layout.widths,
            &measures,
        )
    } else {
        HashMap::new()
    };
    let member_span = |t: &TabId| members.get(t).copied();
    let playing = if genius {
        ardia_state::strip_mode::playing_in(c.state, window_id)
    } else {
        Vec::new()
    };
    let (hidden, edges) =
        crate::sidebar::strip_modes::mode_view_of(crate::sidebar::strip_modes::ModeViewInput {
            even,
            genius,
            counted,
            overflows: pinned,
            playing: &playing,
            slots: &spans,
            view,
            span_of: &member_span,
        });
    crate::sidebar::strip_modes::with(&c.window.id, |s| {
        s.snap_lefts = if even {
            crate::sidebar::strip_modes::snap_stops(&spans, &member_span)
                .into_iter()
                .map(|left| left - flare)
                .collect()
        } else {
            Vec::new()
        };
        s.blocked = held.is_some();
        s.spans = spans;
        s.hidden = hidden;
        s.edges = edges.clone();
    });
    let dragging_in =
        crate::sidebar::strip_drag::external(&c.window.id).map(|(x, y)| (x - frame.origin, y));
    let state = c.host.store().snapshot();
    let incoming = crate::sidebar::strip_drag::incoming(&c.window.id, &state.focus_order)
        .map(|(x, y)| (x - frame.origin, y))
        .or(dragging_in);
    let insert = incoming.and_then(|(x, y)| {
        let strip_x = x - left - flare + flare - dock_span(dock) + scrolled;
        crate::sidebar::strip_drag::incoming_index(&layout.slots, Some(strip_x), y, &|t: &TabId| {
            c.state.in_pinned_container(t.as_str())
        })
    });
    let insert_tab = insert
        .and_then(|i| layout.slots.get(i))
        .and_then(|s| s.tabs.first().cloned());
    let order = &c.window.tab_ids;
    crate::sidebar::strip_drag::set_insert(
        &c.window.id,
        insert.map(|_| {
            insert_tab
                .as_ref()
                .and_then(|t| order.iter().position(|o| o == t))
                .unwrap_or(order.len())
        }),
    );
    let glide_widths = glide_widths
        && crate::sidebar::strip_motion::with(&c.window.id, |m| m.slid_at != Some(now));
    let gliding: Vec<f32> = entries
        .iter()
        .filter(|e| !matches!(e, Entry::Dock(_)))
        .zip(layout.slots.iter())
        .map(|(e, slot)| match e {
            Entry::Member(Member::Tab(id)) => {
                crate::sidebar::strip_motion::with(&c.window.id, |m| {
                    m.chip_width(id.as_str(), ctx.width_of(id), now, glide_widths)
                })
            }
            Entry::Group {
                id,
                collapsed,
                members,
            } => {
                let target =
                    group_target_width(group_chip(id), *collapsed, members, &ctx, &measures);
                crate::sidebar::strip_motion::with(&c.window.id, |m| {
                    m.group(&format!("group:{id}"), !*collapsed, target, now, still)
                        .1
                })
            }
            _ => slot.width,
        })
        .collect();
    let drawn = snapped_widths(&gliding);
    let active_tab_id = c.active.map(|t| &t.id);
    let mut active_strip_span: Option<(f32, f32, Option<GroupId>)> = None;
    let mut active_group_at: Option<f32> = None;
    let drawn_bounds = {
        let mut shift = 0.0;
        entries
            .iter()
            .filter(|e| !matches!(e, Entry::Dock(_)))
            .zip(layout.slots.iter())
            .zip(drawn.iter())
            .filter_map(|((e, slot), width)| {
                let at = dock_span(dock) + slot.left + shift;
                shift += width - slot.width;
                if let Some(active_id) = active_tab_id {
                    match e {
                        Entry::Member(Member::Tab(id)) if id == active_id => {
                            active_strip_span = Some((at, *width, None));
                        }
                        Entry::Member(Member::Split { tabs: ids, .. })
                            if ids.contains(active_id) =>
                        {
                            active_strip_span = Some((at, *width, None));
                        }
                        Entry::Group {
                            id,
                            collapsed,
                            members,
                        } => {
                            if let Some((rel_x, member_w)) = group_active_span(
                                c,
                                id,
                                group_chip(id),
                                *collapsed,
                                members,
                                &ctx,
                                &measures,
                                now,
                                still,
                            ) {
                                active_strip_span = Some((at + rel_x, member_w, Some(id.clone())));
                                active_group_at = Some(at);
                            }
                        }
                        _ => {}
                    }
                }
                top_key(e).map(|key| (key, (at, *width)))
            })
            .collect()
    };
    let allow_strip_glide = !still
        && local_hidden.is_none()
        && dragging_in.is_none()
        && !structural_running
        && !local_moving
        && insert.is_none();
    let strip_glide = match (c.active, active_strip_span) {
        (Some(active_tab), Some((x, width, group))) => {
            crate::sidebar::active_indicator::update_strip(
                c.window.id.as_str(),
                &active_tab.id,
                group.clone(),
                Some((x, width)),
                allow_strip_glide,
            )
            .map(|glide| {
                let surface = c.surface();
                let band = (!frame.floating)
                    .then(|| site_band(&surface, active_tab))
                    .flatten();
                (glide, band, group)
            })
        }
        (Some(active_tab), None) => {
            crate::sidebar::active_indicator::update_strip(
                c.window.id.as_str(),
                &active_tab.id,
                None,
                None,
                false,
            );
            None
        }
        (None, _) => None,
    };
    crate::sidebar::strip_motion::with(&c.window.id, |m| m.drawn_bounds = drawn_bounds);
    let mut items: Vec<AnyElement> = Vec::new();
    let mut slot_index = 0usize;
    let reach = crate::primitives::virtual_list::OVERSCAN;
    let seen_from = scrolled - dock_span(dock) - reach;
    let seen_to = scrolled - dock_span(dock) + page_width + reach;
    let active_tab = c.active.map(|tab| tab.id.clone());
    let cull = layout.slots.len() > crate::primitives::virtual_list::SMALL_LIST_ROWS
        && insert.is_none()
        && !running;
    let mut culled_run: Option<(f32, f32)> = None;
    let mut culled_spacers = 0usize;
    let mut flush_culled = |run: &mut Option<(f32, f32)>, items: &mut Vec<AnyElement>| {
        if let Some((start, end)) = run.take() {
            let index = culled_spacers;
            culled_spacers += 1;
            items.push(
                div()
                    .debug_selector(move || format!("strip-culled-spacer:{index}"))
                    .flex_none()
                    .w(px((end - start).max(0.0)))
                    .into_any_element(),
            );
        }
    };
    for e in &entries {
        let off_screen = cull
            && !matches!(e, Entry::Dock(_))
            && local_hidden != Some(slot_index)
            && layout.slots.get(slot_index).is_some_and(|slot| {
                let shift = crate::sidebar::strip_drag::slot_offset(&c.window.id, slot_index, now);
                let left = slot.left + shift;
                (left + slot.width < seen_from || left > seen_to)
                    && (slot.left + slot.width < seen_from || slot.left > seen_to)
                    && !active_tab.as_ref().is_some_and(|t| slot.tabs.contains(t))
            });
        if off_screen {
            let (run_start, run_end) = slot_outer_span(e, &layout.slots[slot_index]);
            match &mut culled_run {
                Some((_, end)) => *end = run_end,
                None => culled_run = Some((run_start, run_end)),
            }
            slot_index += 1;
            continue;
        }
        flush_culled(&mut culled_run, &mut items);
        let element = match e {
            Entry::Dock(ids) => {
                items.push(pinned_dock(c, ids));
                continue;
            }
            Entry::Member(Member::Tab(id)) => c.state.tab(id.as_str()).map(|tab| {
                tab_chip(
                    c,
                    tab,
                    drawn
                        .get(slot_index)
                        .copied()
                        .unwrap_or_else(|| ctx.width_of(id)),
                )
            }),
            Entry::Member(m) => member(c, m, &ctx),
            Entry::Group {
                id,
                collapsed,
                members,
            } => {
                let group_glide = strip_glide.as_ref().and_then(|(glide, band, group)| {
                    if glide.in_group && group.as_ref() == Some(id) {
                        let group_at = active_group_at?;
                        Some((glide.x - group_at, glide.width, *band))
                    } else {
                        None
                    }
                });
                Some(strip_group(
                    c,
                    GroupView {
                        id,
                        collapsed: *collapsed,
                        members,
                        chip: group_chip(id),
                        drawn: drawn.get(slot_index).copied(),
                        glide: group_glide,
                    },
                    &ctx,
                    &measures,
                ))
            }
        };
        if insert == Some(slot_index) {
            items.push(incoming_gap(layout.widths.chip));
        }
        let current_slot = slot_index;
        slot_index += 1;
        let Some(element) = element else {
            continue;
        };
        let key = top_key(e).unwrap_or_default();
        let opacity = if local_hidden == Some(current_slot) {
            0.0
        } else {
            shown.get(&key).copied().unwrap_or(1.0)
        };
        let offset = offsets.get(&key).copied().unwrap_or(0.0)
            + crate::sidebar::strip_drag::slot_offset(&c.window.id, current_slot, now);
        items.push(
            div()
                .flex_none()
                .relative()
                .left(px(offset))
                .opacity(opacity)
                .when(
                    opacity < 0.999 && local_hidden != Some(current_slot),
                    |this| this.scale(0.95 + 0.05 * opacity),
                )
                .child(element)
                .into_any_element(),
        );
    }
    flush_culled(&mut culled_run, &mut items);
    if insert == Some(slot_index) {
        items.push(incoming_gap(layout.widths.chip));
    }
    let (glow, running) = crate::sidebar::strip_motion::with(&c.window.id, |m| {
        let glow = m.group("drop-glow", incoming.is_some(), 0.0, now, still).0;
        (glow, m.running(now))
    });
    let menu_emit = c.emit.clone();
    let hover_window = c.window.id.clone();
    let move_window = c.window.id.clone();
    let end_window = c.window.id.clone();
    let end_out_window = c.window.id.clone();
    let end_emit = c.emit.clone();
    let end_out_emit = c.emit.clone();
    let end_store = c.host.store().clone();
    let end_out_store = end_store.clone();
    let land = |window: &WindowId,
                store: &ardia_state::BrowserStore,
                emit: &crate::msg::Emit,
                w: &mut gpui::Window,
                cx: &mut gpui::App| {
        let msg = match crate::sidebar::strip_drag::release(window, &store.snapshot().focus_order) {
            Some(crate::sidebar::strip_drag::Release::Across(landing)) => Msg::Stores(vec![
                Action::MoveTab {
                    tab: landing.tab.clone(),
                    window: landing.window,
                    index: landing.index.unwrap_or(usize::MAX),
                },
                Action::ActivateTab { tab: landing.tab },
            ]),
            Some(crate::sidebar::strip_drag::Release::Outside { tab, at }) => Msg::TearOff {
                tabs: vec![tab],
                at,
            },
            None => return,
        };
        emit.send(msg, w, cx);
        cx.refresh_windows();
    };
    let p = *c.p;
    let ring = (left - 4.0, frame.right - 4.0);
    div()
        .id(if frame.floating {
            "tab-strip-floating"
        } else {
            "tab-strip"
        })
        .debug_selector(|| "tab-strip".into())
        .size_full()
        .relative()
        .on_scroll({
            let swipe = crate::sidebar::swipe_handler(c, page_width + flare * 2.0);
            let strip = scroll.clone();
            let snap_window = c.window.id.clone();
            move |event, window, cx| {
                if even {
                    crate::sidebar::strip_modes::user_scrolled(&snap_window, &strip, window, cx);
                }
                user_took_the_strip(&snap_window);
                let dx = match event.delta {
                    gpui::ScrollDelta::Pixels(delta) => f32::from(delta.x),
                    gpui::ScrollDelta::Lines(lines) => lines.x,
                };
                if strip_scrolls_toward(&strip, strip_wheel_along(event.delta)) {
                    crate::sidebar::strip_hover::interrupt(snap_window.as_str(), window);
                    crate::sidebar::strip_counts::note_scrolled(&snap_window, motion_clock::now());
                }
                if strip_scrolls_toward(&strip, dx) {
                    return;
                }
                swipe(event, window, cx);
            }
        })
        .on_hover(move |hovered, w, _| {
            let release = crate::sidebar::strip_motion::with(&hover_window, |m| {
                m.hovered = *hovered;
                (!*hovered).then(|| m.held.take()).flatten().is_some()
            });
            if release {
                w.refresh();
            }
        })
        .on_drag_move({
            let window = c.window.id.clone();
            move |event: &gpui::DragMoveEvent<gpui::ExternalPaths>, w, _| {
                let (x, y) = crate::scale::logical_point(event.event.position);
                crate::sidebar::strip_drag::external_moved(&window, (x, y));
                w.refresh();
            }
        })
        .on_drag_move({
            let window = c.window.id.clone();
            move |event: &gpui::DragMoveEvent<gpui::ExternalItems>, w, _| {
                let (x, y) = crate::scale::logical_point(event.event.position);
                crate::sidebar::strip_drag::external_moved(&window, (x, y));
                w.refresh();
            }
        })
        .on_drop({
            let emit = c.emit.clone();
            let window = c.window.id.clone();
            move |paths: &gpui::ExternalPaths, w, cx| {
                let index = crate::sidebar::strip_drag::external_dropped(&window);
                if let Some(msg) = crate::sidebar::drag::file_drop(&window, index, paths) {
                    emit.send(msg, w, cx);
                }
            }
        })
        .on_drop({
            let emit = c.emit.clone();
            let window = c.window.id.clone();
            move |items: &gpui::ExternalItems, w, cx| {
                let index = crate::sidebar::strip_drag::external_dropped(&window);
                if let Some(msg) = crate::sidebar::drag::items_drop(&window, index, items) {
                    emit.send(msg, w, cx);
                }
            }
        })
        .on_drag_move(move |event: &gpui::DragMoveEvent<TabDrag>, w, cx| {
            let b = w.bounds();
            let at = (
                crate::scale::points(b.origin.x + event.event.position.x),
                crate::scale::points(b.origin.y + event.event.position.y),
            );
            let tab = event.drag(cx).tab.clone();
            let local_at = crate::scale::logical_point(event.event.position);
            let (local_changed, hold) = crate::sidebar::strip_drag::local_moved(
                &move_window,
                local_at,
                crate::sidebar::motion_clock::now(),
            );
            if local_changed {
                w.refresh();
            }
            if let Some(after) = hold {
                retarget_local_later(move_window.clone(), after, w, cx);
            }
            if crate::sidebar::strip_drag::moved(&move_window, &tab, at) {
                cx.refresh_windows();
            }
        })
        .on_drop({
            let drop_window = c.window.id.clone();
            let drop_emit = c.emit.clone();
            move |_: &TabDrag, w, cx| {
                local_commit(&drop_window, &drop_emit, w, cx);
            }
        })
        .on_mouse_up(MouseButton::Left, move |_, w, cx| {
            land(&end_window, &end_store, &end_emit, w, cx)
        })
        .on_mouse_up_out(MouseButton::Left, move |_, w, cx| {
            land(&end_out_window, &end_out_store, &end_out_emit, w, cx)
        })
        .on_mouse_down(MouseButton::Right, move |event, window, cx| {
            menu_emit.send(
                Msg::Menu(Some((MenuTarget::NewTab, event.position))),
                window,
                cx,
            )
        })
        .child(measure_probe(probes))
        .child(bounds_probe(
            c.window.id.clone(),
            c.state.focus_order.clone(),
        ))
        .child(crate::sidebar::strip_motion::frame_driver(
            running
                || revealing
                || local_moving
                || strip_glide.is_some()
                || dragging_in.is_some()
                || (glow > 0.0 && glow < 1.0),
        ))
        .child(
            div()
                .id("tab-strip-clip")
                .debug_selector(|| "tab-strip-clip".into())
                .absolute()
                .left(px(left - flare + clip_shown))
                .top_0()
                .w(px(page_width + flare * 2.0 - clip_shown))
                .h(px(STRIP_HEIGHT))
                .overflow_hidden()
                .child(crate::primitives::edge_fade::edge_fade(
                    div()
                        .id("tab-strip-items")
                        .absolute()
                        .left(px(-clip_shown))
                        .top_0()
                        .bottom_0()
                        .right(px(items_right))
                        .overflow_x_scroll()
                        .track_scroll(&scroll)
                        .flex()
                        .items_start()
                        .gap(px(GAP))
                        .pl(px(flare))
                        .pr(px(if pinned { flare.max(GAP) } else { flare }))
                        .when_some(
                            strip_glide.filter(|(glide, _, _)| !glide.in_group),
                            |this, (glide, band, _)| {
                                this.child(
                                    div()
                                        .id("strip-active-indicator")
                                        .debug_selector(|| "strip-active-indicator".into())
                                        .absolute()
                                        .left(px(flare + glide.x))
                                        .top_0()
                                        .w(px(glide.width))
                                        .h(px(STRIP_HEIGHT))
                                        .child(selected_shape(
                                            &c.surface(),
                                            glide.width,
                                            band,
                                            active_container_wash(c),
                                        )),
                                )
                            },
                        )
                        .when(!ghosts.is_empty(), |this| {
                            this.child(
                                div()
                                    .absolute()
                                    .left(px(flare))
                                    .top_0()
                                    .w_0()
                                    .h_0()
                                    .children(ghosts.iter().map(|g| ghost_chip(c, g, now))),
                            )
                        })
                        .children(items)
                        .when(!pinned, |this| {
                            this.child(
                                div()
                                    .flex_none()
                                    .relative()
                                    .left(px(offsets.get(NEW_TAB_SLOT).copied().unwrap_or(0.0)))
                                    .child(new_tab_buttons(c, None)),
                            )
                        }),
                    strength.0,
                    strength.1,
                ))
                .when(pinned, |this| {
                    this.child(
                        div()
                            .absolute()
                            .top_0()
                            .right(px(flare))
                            .child(new_tab_buttons(
                                c,
                                counted.then(|| {
                                    crate::sidebar::strip_modes::strip_count(c, hidden.0, hidden.1)
                                }),
                            )),
                    )
                }),
        )
        .children(edges.0.map(|tab| {
            crate::sidebar::strip_modes::edge_playing(
                c,
                &tab,
                crate::sidebar::strip_modes::Side::Left(left - flare + clip_shown),
            )
        }))
        .children(edges.1.map(|tab| {
            crate::sidebar::strip_modes::edge_playing(
                c,
                &tab,
                crate::sidebar::strip_modes::Side::Right(
                    frame.right - flare + if pinned { items_right } else { flare },
                ),
            )
        }))
        .when(glow > 0.0 && !frame.floating, |this| {
            this.child(
                div()
                    .absolute()
                    .left(px(ring.0))
                    .right(px(ring.1))
                    .top(px(ITEM_TOP - 1.0))
                    .h(px(ITEM_HEIGHT + 2.0))
                    .rounded(px(tab_radius() + 1.0))
                    .border(px(DROP_RING_WIDTH))
                    .border_color(p.accent)
                    .bg(hsla(c.look.theme.roles.drop_zone_fill))
                    .opacity(glow),
            )
        })
        .into_any_element()
}

pub const STRIP_LABEL_FROM: f32 = 700.0;

pub fn first_tab_clear_of_card(layout: &crate::window::layout::ChromeLayout, strip: Rect) -> f32 {
    layout.card.x - strip.x + layout.frame.radius + FLARE
}

pub fn tab_strip(c: &Chrome, rect: Rect) -> AnyElement {
    let frame = c
        .layout
        .window_frame
        .with_full_screen(c.window.is_full_screen());
    let platform = crate::window::caption_buttons::platform();
    let left = if crate::window::caption_buttons::strip_slot_empty(platform, frame) {
        strip_left(frame.with_full_screen(true), false)
    } else {
        strip_left(
            frame,
            crate::window::caption_buttons::menu_shown(
                platform,
                crate::window::caption_buttons::Spot::Strip,
                frame,
            ),
        ) + crate::window::caption_buttons::leading_overhang(
            platform,
            crate::window::caption_buttons::Spot::Strip,
            frame,
        )
    }
    .max(first_tab_clear_of_card(c.layout, rect));
    let downloads = crate::sidebar::header::has_downloads(c);
    let fit = if rect.w < STRIP_LABEL_FROM {
        crate::sidebar::update_button::Fit::Icon
    } else {
        crate::sidebar::update_button::Fit::Label
    };
    let update = crate::sidebar::update_button::update_button(c, fit);
    let controls =
        96.0 + if downloads {
            CONTROLS_GAP + DOWNLOADS_BOX
        } else {
            0.0
        } + if update.is_some() {
            CONTROLS_GAP + crate::sidebar::update_button::width(c, fit)
        } else {
            0.0
        };
    let corner_room = crate::window::caption_buttons::strip_corner_room(c.layout, platform);
    let right = strip_right(controls) + corner_room;
    div()
        .id("tab-strip-frame")
        .absolute()
        .left(px(rect.x))
        .top(px(rect.y))
        .w(px(rect.w))
        .h(px(rect.h))
        .on_mouse_down(MouseButton::Left, |event, window, _| {
            crate::sidebar::header::titlebar_press(event, window)
        })
        .child(strip_body(
            c,
            StripFrame {
                origin: rect.x,
                width: rect.w,
                left,
                right,
                floating: false,
            },
        ))
        .child(
            div()
                .id("tab-strip-controls")
                .absolute()
                .right(px(8. + corner_room))
                .top(px(MID - 17.0))
                .flex()
                .items_center()
                .gap(px(CONTROLS_GAP))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(crate::sidebar::header::profile_indicator(c, PROFILE_ROOM))
                .children(update)
                .when(downloads, |this| {
                    this.child(crate::sidebar::header::downloads_button(c))
                }),
        )
        .into_any_element()
}

pub const PEEK_PAD: f32 = crate::window::layout::STRIP_PEEK_PAD;
pub const PEEK_HEIGHT: f32 = crate::window::layout::STRIP_PEEK_HEIGHT;
pub const PEEK_HOVER_HEIGHT: f32 = 6.0;
pub const PEEK_IN: std::time::Duration = crate::window::motion::PEEK_IN;
pub const PEEK_OUT: std::time::Duration = crate::window::motion::PEEK_IN;
pub const PEEK_CLOSE_DELAY: std::time::Duration = std::time::Duration::from_millis(200);

#[derive(Clone, Copy, Debug, Default)]
pub struct PeekState {
    pub out: bool,
    pub leave_at: Option<std::time::Instant>,
    pub moved_at: Option<std::time::Instant>,
    pub from: f32,
    pub leave_by_drag: bool,
}

impl PeekState {
    pub fn show(&mut self, now: std::time::Instant) {
        self.leave_at = None;
        self.leave_by_drag = false;
        if !self.out {
            self.from = self.value(now);
            self.out = true;
            self.moved_at = Some(now);
        }
    }

    pub fn leave(&mut self, now: std::time::Instant) {
        self.leave_from(now, false);
    }

    pub fn leave_from(&mut self, now: std::time::Instant, dragging: bool) {
        if self.out && self.leave_at.is_none() {
            self.leave_at = Some(now);
            self.leave_by_drag = dragging;
        }
    }

    pub fn pointer_moved(&mut self, inside: bool, dragging: bool, now: std::time::Instant) -> bool {
        if !self.out {
            return false;
        }
        if !inside {
            let starts = self.leave_at.is_none();
            self.leave_from(now, dragging);
            return starts;
        }
        let keeps = self.leave_at.is_some() && (!dragging || self.leave_by_drag);
        if keeps {
            self.leave_at = None;
            self.leave_by_drag = false;
        }
        keeps
    }

    pub fn tick(&mut self, now: std::time::Instant) {
        if let Some(at) = self.leave_at
            && now.saturating_duration_since(at) >= PEEK_CLOSE_DELAY
        {
            self.from = self.value(now);
            self.out = false;
            self.leave_at = None;
            self.moved_at = Some(now);
        }
    }

    pub fn target(&self) -> f32 {
        if self.out { 1.0 } else { 0.0 }
    }

    pub fn value(&self, now: std::time::Instant) -> f32 {
        let to = self.target();
        let Some(at) = self.moved_at else {
            return to;
        };
        let (length, curve) = crate::window::motion::peek_move(self.out, false);
        let t = now.saturating_duration_since(at).as_secs_f32() / length.as_secs_f32();
        self.from + (to - self.from) * curve.apply(t)
    }

    pub fn running(&self, now: std::time::Instant) -> bool {
        self.leave_at.is_some() || self.sliding(now)
    }

    pub fn sliding(&self, now: std::time::Instant) -> bool {
        self.moved_at.is_some_and(|at| {
            now.saturating_duration_since(at) < crate::window::motion::peek_move(self.out, false).0
        })
    }
}

thread_local! {
    static PEEKS: RefCell<HashMap<WindowId, PeekState>> = RefCell::new(HashMap::new());
}

pub fn forget_window(window: &WindowId) {
    SCROLLS.with(|s| s.borrow_mut().remove(window));
    PEEKS.with(|p| p.borrow_mut().remove(window));
    crate::sidebar::strip_motion::forget(window);
    crate::sidebar::strip_modes::forget(window);
    crate::sidebar::strip_counts::forget(window);
}

pub fn over_peek_edge(x: f32, y: f32, window_width: f32) -> bool {
    (TRAFFIC_LIGHTS_WIDTH..window_width).contains(&x) && (0.0..PEEK_HOVER_HEIGHT).contains(&y)
}

fn over_peek(position: gpui::Point<gpui::Pixels>, rest: Rect, window_width: f32) -> bool {
    let x = crate::scale::points(position.x);
    let y = crate::scale::points(position.y);
    over_peek_edge(x, y, window_width) || over_peek_panel(x, y, rest)
}

pub fn over_peek_panel(x: f32, y: f32, rest: Rect) -> bool {
    let on_panel = (rest.x..=rest.right()).contains(&x) && (rest.y..rest.bottom()).contains(&y);
    let bridging_from_the_edge = (TRAFFIC_LIGHTS_WIDTH.max(rest.x)..=rest.right()).contains(&x)
        && (0.0..rest.y).contains(&y);
    on_panel || bridging_from_the_edge
}

pub fn reset_peek(window: &WindowId) {
    PEEKS.with(|p| {
        p.borrow_mut().remove(window);
    });
}

pub(crate) fn with_peek<R>(window: &WindowId, f: impl FnOnce(&mut PeekState) -> R) -> R {
    PEEKS.with(|p| f(p.borrow_mut().entry(window.clone()).or_default()))
}

fn reveal_peek(window: &WindowId) -> (bool, bool) {
    with_peek(window, |p| {
        let was_out = p.out;
        let changed = !was_out || p.leave_at.is_some();
        if changed {
            p.show(crate::sidebar::motion_clock::now());
        }
        (changed, !was_out)
    })
}

pub fn peek_controls_first(frame: crate::window::caption_buttons::WindowFrame) -> [f32; 2] {
    let row = crate::window::caption_buttons::spot_metrics(frame);
    [
        PEEK_CONTROLS_LEFT + row.lead + row.button / 2.0,
        PEEK_HEIGHT / 2.0,
    ]
}

pub const PEEK_CONTROLS_LEFT: f32 = 8.0;

pub fn peek_controls_room(count: usize, frame: crate::window::caption_buttons::WindowFrame) -> f32 {
    if count == 0 {
        0.0
    } else {
        count as f32 * crate::window::caption_buttons::spot_metrics(frame).pitch + 4.0
    }
}

pub struct StripPeekSurface {
    pub keep_active: bool,
    pub painted: Option<crate::window::backdrop_fallback::PanelFallback>,
    pub reduce_motion: bool,
}

pub fn strip_peek(c: &Chrome, controls: Vec<AnyElement>, surface: StripPeekSurface) -> AnyElement {
    let window_width = c.layout.width;
    let rest = c.layout.resting_strip_peek();
    let radius = c.layout.frame.peek.radius;
    let controls_room = peek_controls_room(controls.len(), c.layout.window_frame);
    let now = crate::sidebar::motion_clock::now();
    let (slide, running, sliding) = with_peek(&c.window.id, |p| {
        p.tick(now);
        if surface.reduce_motion {
            (p.target(), p.leave_at.is_some(), false)
        } else {
            (p.value(now), p.running(now), p.sliding(now))
        }
    });
    let rect = c.layout.strip_peek_at(slide);
    let enter_window = c.window.id.clone();
    let auto_hide_tabs = c.state.settings.auto_hide_tabs;
    let hold_window = c.window.id.clone();
    let panel_window = c.window.id.clone();
    let exit_window = c.window.id.clone();
    let pointer_window = c.window.id.clone();
    let release_window = c.window.id.clone();
    div()
        .absolute()
        .inset_0()
        .child(crate::sidebar::strip_motion::frame_driver(
            running && !sliding,
        ))
        .child(crate::sidebar::strip_motion::interactive_frame_driver(
            sliding,
        ))
        .child(
            canvas(
                |_, _, _| {},
                move |_, _, window, _| {
                    window.on_mouse_event(move |_: &gpui::MouseExitEvent, phase, w, cx| {
                        if phase == gpui::DispatchPhase::Capture {
                            let dragging = cx.has_active_drag();
                            with_peek(&exit_window, |p| {
                                p.leave_from(crate::sidebar::motion_clock::now(), dragging)
                            });
                            w.refresh();
                        }
                    });
                    window.on_mouse_event(move |event: &gpui::MouseMoveEvent, phase, w, cx| {
                        if phase != gpui::DispatchPhase::Capture {
                            return;
                        }
                        let inside = over_peek(event.position, rest, window_width);
                        let dragging = event.pressed_button.is_some() || cx.has_active_drag();
                        let changed = with_peek(&pointer_window, |p| {
                            p.pointer_moved(inside, dragging, crate::sidebar::motion_clock::now())
                        });
                        if changed {
                            w.refresh();
                        }
                    });
                    window.on_mouse_event(move |event: &gpui::MouseUpEvent, phase, w, _| {
                        if phase != gpui::DispatchPhase::Capture {
                            return;
                        }
                        let inside = over_peek(event.position, rest, window_width);
                        let changed = with_peek(&release_window, |p| {
                            p.pointer_moved(inside, false, crate::sidebar::motion_clock::now())
                        });
                        if changed {
                            w.refresh();
                        }
                    });
                },
            )
            .absolute()
            .size_0(),
        )
        .child(
            div()
                .id("strip-peek-edge")
                .debug_selector(|| "strip-peek-edge".into())
                .absolute()
                .left(px(TRAFFIC_LIGHTS_WIDTH))
                .right_0()
                .top_0()
                .h(px(PEEK_HOVER_HEIGHT))
                .on_mouse_move(move |event, w, cx| {
                    if event.pressed_button.is_some() || cx.has_active_drag() {
                        return;
                    }
                    let (changed, opened) = reveal_peek(&enter_window);
                    if opened {
                        w.hold_interactive_motion();
                        ardia_telemetry::counts::count("tab_strip_peeks");
                        if !auto_hide_tabs {
                            ardia_telemetry::counts::count("tab_peeks_with_auto_hide_off");
                        }
                    }
                    if changed {
                        w.refresh();
                    }
                }),
        )
        .when(slide > 0.0, |this| {
            this.child(
                crate::sidebar::peek_backdrop::floating_card(
                    div()
                        .id("strip-peek")
                        .debug_selector(|| "strip-peek".into()),
                    c.look,
                    crate::sidebar::peek_backdrop::FloatingCard {
                        backdrop_id: "strip-peek-backdrop",
                        window: [c.layout.width, c.layout.height],
                        rect,
                        radius,
                        keep_active: surface.keep_active,
                        painted: surface.painted,
                    },
                    div()
                        .absolute()
                        .left_0()
                        .right_0()
                        .top(px(PEEK_PAD - ITEM_TOP))
                        .h(px(STRIP_HEIGHT))
                        .child(strip_body(
                            c,
                            StripFrame {
                                origin: rect.x,
                                width: rect.w,
                                left: PEEK_CONTROLS_LEFT + controls_room,
                                right: crate::window::caption_buttons::strip_body_right(
                                    c.layout,
                                    crate::window::caption_buttons::platform(),
                                    rect.right(),
                                    8.0,
                                ),
                                floating: true,
                            },
                        )),
                )
                .on_mouse_move(move |event, w, cx| {
                    if event.pressed_button.is_some() || cx.has_active_drag() {
                        return;
                    }
                    if reveal_peek(&hold_window).0 {
                        w.refresh();
                    }
                })
                .on_mouse_down(MouseButton::Left, move |_, _, _| {
                    with_peek(&panel_window, |p| p.leave_at = None);
                })
                .overflow_hidden()
                .children(controls),
            )
        })
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_floating_active_split_lifts_its_favicon_against_the_card_it_draws() {
        let state = crate::mock::fresh_state();
        let look = crate::look::Look::new(&state, "missing", gpui::WindowAppearance::Dark);
        let pixels = image::RgbaImage::from_pixel(16, 16, image::Rgba([0x0C, 0x0C, 0x0E, 255]));
        let mut png = std::io::Cursor::new(Vec::new());
        pixels
            .write_to(&mut png, image::ImageFormat::Png)
            .expect("a png");
        let image = std::sync::Arc::new(gpui::Image::from_bytes(
            gpui::ImageFormat::Png,
            png.into_inner(),
        ));
        let tone = crate::primitives::favicon::favicon_tone(&image).expect("a tone");
        let favicon = Favicon::Image(image);
        let light_site: Hsla = gpui::rgb(0xF4F4F4).into();
        let tinted = row_look::ContainerMark {
            color: gpui::rgb(0x3366FF).into(),
            style: ContainerIndicator::Tint,
        };
        assert_eq!(
            selected_fills(&look.p, Some(light_site), Some(tinted), true),
            vec![look.p.card],
            "a floating chip paints only its card"
        );
        let card = row_look::surfaces_under(&look, &[look.p.card]);
        let on_card = |lift: ardia_theme::FaviconLift| {
            ardia_theme::favicon_lift::shown_favicon_contrast(tone, &card, lift.chip, 1.0)
        };
        let against_the_band = selected_chip_lift(&look, &favicon, Some(light_site), None, false);
        assert_eq!(
            against_the_band.chip, None,
            "the light band would hide the need"
        );
        assert!(
            on_card(against_the_band) < 2.0,
            "so on the card it stays faint"
        );
        let floating = selected_chip_lift(&look, &favicon, Some(light_site), None, true);
        assert!(
            floating.chip.is_some(),
            "the floating split lifts against its card"
        );
        assert!(on_card(floating) >= ardia_theme::favicon_lift::CHIP_CONTRAST);
    }

    #[test]
    fn a_favicon_matching_the_active_tabs_site_band_is_lifted_against_the_band() {
        let state = crate::mock::fresh_state();
        let look = crate::look::Look::new(&state, "missing", gpui::WindowAppearance::Dark);
        let pixels = image::RgbaImage::from_pixel(16, 16, image::Rgba([0x90, 0x90, 0x90, 255]));
        let mut png = std::io::Cursor::new(Vec::new());
        pixels
            .write_to(&mut png, image::ImageFormat::Png)
            .expect("a png");
        let image = std::sync::Arc::new(gpui::Image::from_bytes(
            gpui::ImageFormat::Png,
            png.into_inner(),
        ));
        let tone = crate::primitives::favicon::favicon_tone(&image).expect("a tone");
        let favicon = Favicon::Image(image);
        let band: Hsla = gpui::rgb(0x909090).into();
        let on_band =
            row_look::surfaces_under(&look, &selected_fills(&look.p, Some(band), None, false));
        assert_eq!(
            on_band.map(|surface| surface.to_u8()),
            [[0x90, 0x90, 0x90, 255]; 2]
        );
        let shown = |lift: ardia_theme::FaviconLift| {
            ardia_theme::favicon_lift::shown_favicon_contrast(tone, &on_band, lift.chip, 1.0)
        };
        let tint_only = row_look::favicon_lift(&look, &favicon);
        assert_eq!(
            tint_only.chip, None,
            "against the sidebar tint the icon reads fine"
        );
        assert!(
            shown(tint_only) < 1.05,
            "the tint-only lift leaves it 1:1 on the band"
        );
        let tinted = row_look::ContainerMark {
            color: gpui::rgb(0x3366FF).into(),
            style: ContainerIndicator::Tint,
        };
        for container in [None, Some(tinted)] {
            let surfaces = row_look::surfaces_under(
                &look,
                &selected_fills(&look.p, Some(band), container, false),
            );
            let lifted = selected_chip_lift(&look, &favicon, Some(band), container, false);
            let contrast = ardia_theme::favicon_lift::shown_favicon_contrast(
                tone,
                &surfaces,
                lifted.chip,
                1.0,
            );
            assert!(
                lifted.chip.is_some(),
                "the active tab lifts against its band"
            );
            assert!(
                contrast >= ardia_theme::favicon_lift::CHIP_CONTRAST,
                "{contrast:.2}:1 on the band with {container:?}"
            );
        }
    }

    struct Probe;

    impl gpui::Render for Probe {
        fn render(
            &mut self,
            _: &mut gpui::Window,
            _: &mut gpui::Context<Self>,
        ) -> impl IntoElement {
            div()
                .size_full()
                .child(measure_probe(vec![("Strip Probe Group".into(), 12.0)]))
        }
    }

    #[gpui::test]
    fn a_measured_group_title_asks_for_another_frame(cx: &mut gpui::TestAppContext) {
        let (_, cx) = cx.add_window_view(|_, _| Probe);
        cx.update(|window, _| window.refresh());
        cx.run_until_parked();
        assert!(measured("Strip Probe Group", 12.0).is_some());
        assert!(cx.update(|window, cx| window.simulate_next_frame(cx)) > 0);
    }

    #[test]
    fn a_folder_cell_moves_all_its_members_before_the_cell_it_lands_on() {
        let members = vec![TabId::new("f1"), TabId::new("f2")];
        let moves = folder_cell_moves(&members, &TabId::new("t"));
        assert_eq!(moves.len(), 2);
        assert!(moves.iter().all(|m| matches!(m, Msg::DropTab { before: Some(b), pin: Some(true), .. } if b.as_str() == "t")));
        assert!(folder_cell_moves(&members, &TabId::new("f2")).is_empty());
    }

    #[test]
    fn the_selected_strip_face_rings_unless_the_top_app_is_filled() {
        use ardia_state::settings::SelectedTopApp;
        assert_eq!(strip_ring_width(SelectedTopApp::Ring), PINNED_RING_STROKE);
        assert_eq!(
            strip_ring_width(SelectedTopApp::Outline),
            PINNED_RING_STROKE
        );
        assert_eq!(strip_ring_width(SelectedTopApp::Fill), 0.0);
        assert_eq!(dock_face_glass(true, false).rest, Some(GlassState::Active));
        assert_eq!(dock_face_glass(false, false).rest, None);
    }

    #[test]
    fn strip_minimums_follow_the_dia_rules() {
        assert_eq!(strip_minimum(true, true), 128.0);
        assert_eq!(strip_minimum(false, true), 32.0);
        assert_eq!(strip_minimum(false, false), 64.0);
    }

    #[test]
    fn the_peek_slides_in_and_leaves_after_a_short_delay() {
        let now = std::time::Instant::now();
        let mut peek = PeekState::default();
        assert_eq!(peek.value(now), 0.0);
        peek.show(now);
        assert_eq!(peek.value(now), 0.0);
        assert_eq!(peek.value(now + PEEK_IN), 1.0);
        peek.leave(now + PEEK_IN);
        peek.tick(now + PEEK_IN + PEEK_CLOSE_DELAY / 2);
        assert!(peek.out);
        peek.tick(now + PEEK_IN + PEEK_CLOSE_DELAY);
        assert!(!peek.out);
        assert_eq!(peek.value(now + PEEK_IN + PEEK_CLOSE_DELAY + PEEK_OUT), 0.0);
    }

    #[test]
    fn a_slow_pointer_from_the_top_edge_down_to_the_peeked_strip_never_leaves_it() {
        let width = 1200.0;
        for inset in 0u8..=12 {
            let frame = ardia_theme::layout::PageFrame::default_window(f32::from(inset));
            let rest = crate::window::layout::strip_peek_rect(frame, width, 1.0);
            for x in [TRAFFIC_LIGHTS_WIDTH, width / 2.0, rest.right()] {
                let mut y = 0.0;
                while y < rest.bottom() {
                    assert!(
                        over_peek_edge(x, y, width) || over_peek_panel(x, y, rest),
                        "inset {inset}: ({x}, {y}) between the top edge and the strip starts its close delay"
                    );
                    y += 0.25;
                }
            }
            let beside = [width - 2.0, PEEK_HOVER_HEIGHT + 4.0];
            let lights = [rest.x + 20.0, 2.0];
            if beside[0] <= rest.right() || lights[1] >= rest.y {
                continue;
            }
            for [x, y] in [beside, lights] {
                assert!(
                    !over_peek_edge(x, y, width) && !over_peek_panel(x, y, rest),
                    "inset {inset}: ({x}, {y}) beside the strip or over the window buttons holds it open"
                );
            }
        }
    }

    #[test]
    fn the_strip_starts_after_the_window_buttons() {
        use crate::window::caption_buttons::WindowFrame;
        assert_eq!(strip_left(WindowFrame::OWN, false), 86.0);
        assert_eq!(strip_left(WindowFrame::OWN, true), 86.0);
        assert_eq!(strip_left(WindowFrame::own(true), false), 8.0);
        assert!(
            strip_left(WindowFrame::own(true), true)
                >= full_screen_menu_right(WindowFrame::own(true)) + LIGHTS_GAP,
            "a full-screen strip leaves the Menu its own room"
        );
        assert!(full_screen_menu_right(WindowFrame::own(true)) > 8.0);
        assert_eq!(strip_right(0.0), 84.0);
        assert_eq!(strip_right(130.0), 144.0);
    }

    #[test]
    fn merged_culled_spacers_preserve_exact_slot_coordinates_with_groups() {
        let chip = |_: &GroupId| 64.0;
        let folder = |_: &GroupId| 50.0;
        let none = |_: &TabId| false;
        let measures = Measures {
            group_chip: &chip,
            folder_chip: &folder,
            needs_title: &none,
            new_tab_room: NEW_TAB_ROOM,
        };
        let mut entries = Vec::new();
        for i in 0..10 {
            entries.push(Entry::Member(Member::Tab(TabId::new(format!("a{i}")))));
        }
        entries.push(Entry::Group {
            id: GroupId::new("g0"),
            collapsed: false,
            members: (0..4)
                .map(|i| Member::Tab(TabId::new(format!("g0_{i}"))))
                .collect(),
        });
        for i in 0..10 {
            entries.push(Entry::Member(Member::Tab(TabId::new(format!("b{i}")))));
        }
        entries.push(Entry::Group {
            id: GroupId::new("g1"),
            collapsed: true,
            members: (0..3)
                .map(|i| Member::Tab(TabId::new(format!("g1_{i}"))))
                .collect(),
        });
        for i in 0..10 {
            entries.push(Entry::Member(Member::Tab(TabId::new(format!("c{i}")))));
        }
        let active = TabId::new("b5");
        let fit = strip_fit(&entries, &active, 1000.0, &measures);
        let layout = layout_strip(&entries, &active, 1000.0, &measures, fit, None);

        let visible_range = 14usize..20usize;
        let mut flex_x = 0.0f32;
        let mut first_item = true;
        let mut spacers = 0usize;
        let mut run: Option<(f32, f32)> = None;
        for (idx, (e, slot)) in entries.iter().zip(layout.slots.iter()).enumerate() {
            if !visible_range.contains(&idx) {
                let (s, end) = slot_outer_span(e, slot);
                match &mut run {
                    Some((_, cur_end)) => *cur_end = end,
                    None => run = Some((s, end)),
                }
                continue;
            }
            if let Some((s, end)) = run.take() {
                if !first_item {
                    flex_x += GAP;
                }
                flex_x += end - s;
                first_item = false;
                spacers += 1;
            }
            if !first_item {
                flex_x += GAP;
            }
            let (ml, mr) = match e {
                Entry::Group { .. } => (GROUP_MARGIN_LEFT, GROUP_MARGIN_RIGHT),
                _ => (0.0, 0.0),
            };
            let placed_left = flex_x + ml;
            assert!(
                (placed_left - slot.left).abs() < 1e-3,
                "slot {idx}: placed {placed_left} != expected {}",
                slot.left
            );
            flex_x += ml + slot.width + mr;
            first_item = false;
        }
        if let Some((s, end)) = run.take() {
            if !first_item {
                flex_x += GAP;
            }
            flex_x += end - s;
            spacers += 1;
        }
        assert_eq!(spacers, 2);
        let expected_end = layout
            .slots
            .last()
            .zip(entries.last())
            .map_or(0.0, |(slot, e)| slot_outer_span(e, slot).1);
        assert!((flex_x - expected_end).abs() < 1e-2);
    }

    #[test]
    fn grouped_third_pane_split_matches_member_width_and_chip_width() {
        let p1 = TabId::new("p1");
        let p2 = TabId::new("p2");
        let p3 = TabId::new("p3");
        let split = Member::Split {
            id: "s1".into(),
            tabs: vec![p1.clone(), p2.clone(), p3.clone()],
        };
        let needs: HashSet<TabId> = [p2].into_iter().collect();
        let widths = TabWidths {
            chip: 44.0,
            titled: 96.0,
            selected: 160.0,
        };
        let needs_fn = |t: &TabId| needs.contains(t);
        let ctx = StripCtx {
            active: p3.clone(),
            widths,
            needs: &needs_fn,
        };
        let measures = Measures {
            group_chip: &|_| 80.0,
            folder_chip: &|_| 60.0,
            needs_title: &needs_fn,
            new_tab_room: 32.0,
        };
        let layout_w = member_width(&split, widths, &p3, &measures);
        let chip_w = split_chip_width(&split, &ctx);
        let Member::Split { ref tabs, .. } = split else {
            unreachable!()
        };
        let rendered_panes = crate::sidebar::strip_layout::split_shown_tabs(tabs, &p3);
        assert_eq!(rendered_panes, vec![p3, p1]);
        assert_eq!(layout_w, widths.selected + widths.chip);
        assert_eq!(chip_w, layout_w);
    }
}
