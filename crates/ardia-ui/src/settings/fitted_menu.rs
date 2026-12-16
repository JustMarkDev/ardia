use gpui::{AnyElement, IntoElement, ParentElement, SharedString, Styled, div, prelude::*};

use crate::msg::Msg;
use crate::primitives::controls::{MenuRow, separator, surface_popover};
use crate::primitives::icons::Icon;
use crate::scale::px;
use crate::settings::SettingsWindowView;
use crate::settings::panes::place_menu;

pub const MENU_MARGIN: f32 = ardia_theme::tokens::space::M;
pub const MENU_GAP: f32 = ardia_theme::tokens::space::XXS;
const FITTED_MENU_COMMAND: &str = "settings:fittedMenu:";
pub const MENU_ACTIVE_COMMAND: &str = "settings:menuActive:";

pub fn fitted_menu_command(id: &str) -> SharedString {
    SharedString::from(format!("{FITTED_MENU_COMMAND}{id}"))
}

pub fn fitted_menu_of(command: &str) -> Option<&str> {
    command.strip_prefix(FITTED_MENU_COMMAND)
}

#[derive(Default)]
pub struct FittedItem {
    pub id: SharedString,
    pub label: SharedString,
    pub checked: bool,
    pub verbatim: bool,
    pub msgs: Vec<Msg>,
    pub icon: Option<Icon>,
    pub separated: bool,
    pub state: ItemState,
}

#[derive(Clone, Copy, Default)]
pub struct ItemState {
    pub disabled: bool,
    pub destructive: bool,
}

fn pick_menu_item(
    emit: &crate::msg::Emit,
    msgs: &[Msg],
    window: &mut gpui::Window,
    cx: &mut gpui::App,
) {
    emit.send(Msg::CloseOverlays, window, cx);
    for msg in msgs {
        emit.send(msg.clone(), window, cx);
    }
}

pub fn fitted_menu(
    view: &SettingsWindowView,
    id: SharedString,
    width: f32,
    items: Vec<FittedItem>,
) -> AnyElement {
    let p = view.look.p;
    let viewport = view.menu_viewport;
    let trigger = view
        .menu_anchors
        .borrow()
        .get(&id)
        .copied()
        .unwrap_or_else(|| {
            gpui::Bounds::new(
                gpui::point(viewport.width, gpui::Pixels::ZERO),
                gpui::Size::default(),
            )
        });
    let separators = items
        .iter()
        .enumerate()
        .filter(|(index, item)| *index > 0 && item.separated)
        .count();
    let rows_height = items.len() as f32 * ardia_theme::layout::panel::ROW_HEIGHT
        + separators as f32 * (0.5 + 2.0 * ardia_theme::layout::panel::SEPARATOR_GAP)
        + 2.0 * ardia_theme::layout::panel::LIST_PADDING;
    let place = place_menu(
        trigger,
        viewport,
        f32::from(px(width)),
        f32::from(px(rows_height)),
        f32::from(px(MENU_GAP)),
        f32::from(px(MENU_MARGIN)),
    );
    let count = items.len();
    let enabled: Vec<bool> = items.iter().map(|item| !item.state.disabled).collect();
    let start = items
        .iter()
        .position(|item| item.checked && !item.state.disabled)
        .or_else(|| enabled.iter().position(|on| *on))
        .unwrap_or(0);
    let active = view
        .menu_active
        .unwrap_or(start)
        .min(count.saturating_sub(1));
    let picks: Vec<Option<Vec<Msg>>> = items
        .iter()
        .map(|item| (!item.state.disabled).then(|| item.msgs.clone()))
        .collect();
    let rows: Vec<AnyElement> = items
        .into_iter()
        .enumerate()
        .map(|(index, item)| {
            let emit = view.emit.clone();
            let msgs = item.msgs;
            let row = if item.verbatim {
                MenuRow::raw(item.id, item.label, &p)
            } else {
                MenuRow::new(item.id, item.label, &p)
            };
            let row = row
                .when_some(item.icon, MenuRow::icon)
                .checked(item.checked)
                .disabled(item.state.disabled)
                .destructive(item.state.destructive)
                .selected(index == active)
                .on_click(move |_, window, cx| pick_menu_item(&emit, &msgs, window, cx));
            if index > 0 && item.separated {
                div()
                    .flex()
                    .flex_col()
                    .child(separator(&p))
                    .child(row)
                    .into_any_element()
            } else {
                row.into_any_element()
            }
        })
        .collect();
    let keys = view.emit.clone();
    let dismiss = view.emit.clone();
    let selector = id.clone();
    let dismiss_id = SharedString::from(format!("{id}-dismiss"));
    let rows_id = SharedString::from(format!("{id}-rows"));
    let rows_room =
        (place.max_height - 2.0 * f32::from(px(ardia_theme::layout::panel::LIST_PADDING))).max(0.0);
    let dismiss_selector = dismiss_id.clone();
    let edge = if place.above {
        place.top + f32::from(px(rows_height)).min(place.max_height)
    } else {
        place.top
    };
    gpui::deferred(
        div()
            .absolute()
            .child(
                gpui::anchored()
                    .position(gpui::point(gpui::Pixels::ZERO, gpui::Pixels::ZERO))
                    .child(
                        div()
                            .id(dismiss_id)
                            .debug_selector(move || dismiss_selector.to_string())
                            .occlude()
                            .w(viewport.width)
                            .h(viewport.height)
                            .on_any_mouse_down(move |_, window, cx| {
                                cx.stop_propagation();
                                dismiss.send(Msg::CloseOverlays, window, cx);
                            }),
                    ),
            )
            .child(
                gpui::anchored()
                    .when(place.above, |this| this.anchor(gpui::Anchor::BottomLeft))
                    .position(gpui::point(gpui::px(place.left), gpui::px(edge)))
                    .child(
                        surface_popover(id, p.glass, width, &p)
                            .debug_selector(move || selector.to_string())
                            .occlude()
                            .w(gpui::px(place.width))
                            .track_focus(&view.menu_focus)
                            .on_key_down(move |event: &gpui::KeyDownEvent, window, cx| {
                                let go = match event.keystroke.key.as_str() {
                                    "down" => Some(
                                        (active + 1..count).find(|&i| enabled[i]).unwrap_or(active),
                                    ),
                                    "up" => Some(
                                        (0..active).rev().find(|&i| enabled[i]).unwrap_or(active),
                                    ),
                                    "home" | "pageup" => {
                                        Some(enabled.iter().position(|on| *on).unwrap_or(active))
                                    }
                                    "end" | "pagedown" => {
                                        Some(enabled.iter().rposition(|on| *on).unwrap_or(active))
                                    }
                                    "enter" | "space" => {
                                        if let Some(Some(msgs)) = picks.get(active) {
                                            pick_menu_item(&keys, msgs, window, cx);
                                        }
                                        None
                                    }
                                    "escape" => {
                                        keys.send(Msg::CloseOverlays, window, cx);
                                        None
                                    }
                                    _ => return,
                                };
                                cx.stop_propagation();
                                if let Some(index) = go {
                                    keys.send(
                                        Msg::Command(SharedString::from(format!(
                                            "{MENU_ACTIVE_COMMAND}{index}"
                                        ))),
                                        window,
                                        cx,
                                    );
                                }
                            })
                            .child(
                                div()
                                    .id(rows_id)
                                    .flex()
                                    .flex_col()
                                    .max_h(gpui::px(rows_room))
                                    .overflow_y_scroll()
                                    .track_scroll(&view.menu_scroll)
                                    .children(rows),
                            ),
                    ),
            ),
    )
    .with_priority(2)
    .into_any_element()
}
