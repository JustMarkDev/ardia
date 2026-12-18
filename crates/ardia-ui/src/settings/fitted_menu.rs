use futures::channel::oneshot;

use gpui::{
    AnyElement, App, Bounds, Context, Entity, FocusHandle, IntoElement, ParentElement, Pixels,
    Render, ScrollHandle, SharedString, Size, Styled, Window, div, prelude::*,
};

use crate::host::{NativeMenuItem, UiHost};
use crate::look::Palette;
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
    pub swatch: Option<ardia_theme::RgbaColor>,
    pub submenu: Submenu,
    pub separated: bool,
    pub state: ItemState,
}

#[derive(Clone, Copy, Default, PartialEq)]
pub enum Submenu {
    #[default]
    None,
    Open,
    Back,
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
    mut items: Vec<FittedItem>,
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
    let emit = view.emit.clone();
    let picks: Vec<_> = items
        .iter_mut()
        .map(|item| std::mem::take(&mut item.msgs))
        .collect();
    render_surface(
        Surface {
            p,
            viewport,
            trigger,
            focus: &view.menu_focus,
            scroll: &view.menu_scroll,
            active: view.menu_active,
            priority: 2,
        },
        id,
        width,
        items,
        move |event, window, cx| match event {
            MenuEvent::Pick(index) => pick_menu_item(&emit, &picks[index], window, cx),
            MenuEvent::Dismiss => emit.send(Msg::CloseOverlays, window, cx),
            MenuEvent::Active(index) => emit.send(
                Msg::Command(SharedString::from(format!("{MENU_ACTIVE_COMMAND}{index}"))),
                window,
                cx,
            ),
        },
    )
}

enum MenuEvent {
    Pick(usize),
    Active(usize),
    Dismiss,
}

struct Surface<'a> {
    p: Palette,
    viewport: Size<Pixels>,
    trigger: Bounds<Pixels>,
    focus: &'a FocusHandle,
    scroll: &'a ScrollHandle,
    active: Option<usize>,
    priority: usize,
}

fn render_surface(
    surface: Surface<'_>,
    id: SharedString,
    width: f32,
    items: Vec<FittedItem>,
    handle: impl Fn(MenuEvent, &mut Window, &mut App) + 'static,
) -> AnyElement {
    let handle = std::rc::Rc::new(handle);
    let Surface {
        p,
        viewport,
        trigger,
        focus,
        scroll,
        active,
        priority,
    } = surface;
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
    let active = active.unwrap_or(start).min(count.saturating_sub(1));
    let enter_submenu = items
        .get(active)
        .is_some_and(|i| i.submenu == Submenu::Open && !i.state.disabled);
    let back = items.first().is_some_and(|i| i.submenu == Submenu::Back);
    let rows: Vec<AnyElement> = items
        .into_iter()
        .enumerate()
        .map(|(index, item)| {
            let pick = handle.clone();
            let row = if item.verbatim {
                MenuRow::raw(item.id, item.label, &p)
            } else {
                MenuRow::new(item.id, item.label, &p)
            };
            let row = row
                .when_some(item.icon, MenuRow::icon)
                .check_column(item.swatch.is_some())
                .swatch(item.swatch.map(crate::primitives::theme_bridge::hsla))
                .trailing_icon((item.submenu == Submenu::Open).then_some(Icon::ChevronRight))
                .checked(item.checked)
                .disabled(item.state.disabled)
                .destructive(item.state.destructive)
                .selected(index == active)
                .on_click(move |_, window, cx| pick(MenuEvent::Pick(index), window, cx));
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
    let dismiss = handle.clone();
    let escape = handle.clone();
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
                                dismiss(MenuEvent::Dismiss, window, cx);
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
                            .track_focus(focus)
                            .on_action(move |_: &crate::keybindings::Dismiss, window, cx| {
                                cx.stop_propagation();
                                escape(MenuEvent::Dismiss, window, cx);
                            })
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
                                    "left" if back => {
                                        handle(MenuEvent::Pick(0), window, cx);
                                        None
                                    }
                                    "right" if enter_submenu => {
                                        handle(MenuEvent::Pick(active), window, cx);
                                        None
                                    }
                                    "enter" | "space" => {
                                        if enabled.get(active) == Some(&true) {
                                            handle(MenuEvent::Pick(active), window, cx);
                                        }
                                        None
                                    }
                                    "escape" => {
                                        handle(MenuEvent::Dismiss, window, cx);
                                        None
                                    }
                                    _ => return,
                                };
                                cx.stop_propagation();
                                if let Some(index) = go {
                                    handle(MenuEvent::Active(index), window, cx);
                                }
                            })
                            .child(
                                div()
                                    .id(rows_id)
                                    .flex()
                                    .flex_col()
                                    .max_h(gpui::px(rows_room))
                                    .overflow_y_scroll()
                                    .track_scroll(scroll)
                                    .children(rows),
                            ),
                    ),
            ),
    )
    .with_priority(priority)
    .into_any_element()
}

#[derive(Default)]
pub(crate) struct Popup(Option<OpenMenu>);

pub(crate) struct PopupItems {
    pub items: Vec<NativeMenuItem>,
    pub verbatim: bool,
}

impl From<Vec<NativeMenuItem>> for PopupItems {
    fn from(items: Vec<NativeMenuItem>) -> Self {
        Self {
            items,
            verbatim: false,
        }
    }
}

struct OpenMenu {
    _focus_out: gpui::Subscription,
    verbatim: bool,
    items: Vec<NativeMenuItem>,
    submenu: Option<usize>,
    answer: oneshot::Sender<Option<String>>,
    trigger: Bounds<Pixels>,
    p: Palette,
    focus: FocusHandle,
    previous: Option<FocusHandle>,
    scroll: ScrollHandle,
    active: Option<usize>,
}

impl Popup {
    pub(crate) fn show(
        popup: &Entity<Self>,
        host: &dyn UiHost,
        items: impl Into<PopupItems>,
        trigger: Bounds<Pixels>,
        p: Palette,
        window: &mut Window,
        cx: &mut App,
    ) -> oneshot::Receiver<Option<String>> {
        let PopupItems { items, verbatim } = items.into();
        if host.native_menus()
            && let Some(reply) = host.show_menu(items.clone())
        {
            return reply;
        }
        let (answer, reply) = oneshot::channel();
        popup.update(cx, |popup, cx| {
            let focus = cx.focus_handle();
            let previous = window.focused(cx);
            popup.0 = Some(OpenMenu {
                _focus_out: cx.on_focus_out(&focus, window, |_, _, window, cx| {
                    cx.defer_in(window, |popup, window, cx| {
                        popup.handle(MenuEvent::Dismiss, window, cx);
                    });
                }),
                verbatim,
                items,
                submenu: None,
                answer,
                trigger,
                p,
                focus: focus.clone(),
                previous,
                scroll: ScrollHandle::new(),
                active: None,
            });
            window.defer(cx, move |window, cx| window.focus(&focus, cx));
            cx.notify();
        });
        reply
    }

    fn handle(&mut self, event: MenuEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some(menu) = self.0.as_mut() else { return };
        cx.notify();
        let choice = match event {
            MenuEvent::Active(index) => {
                menu.active = Some(index);
                menu.scroll.scroll_to_item(index);
                return;
            }
            MenuEvent::Pick(index) => {
                if menu.submenu.is_some() && index == 0 {
                    menu.submenu = None;
                    menu.active = None;
                    return;
                }
                let items = menu
                    .submenu
                    .map_or(menu.items.as_slice(), |i| &menu.items[i].children);
                let Some((slot, item)) = items
                    .iter()
                    .enumerate()
                    .filter(|(_, i)| !i.separator)
                    .nth(index - usize::from(menu.submenu.is_some()))
                else {
                    return;
                };
                if !item.enabled {
                    return;
                }
                if !item.children.is_empty() {
                    menu.submenu = Some(slot);
                    menu.active = None;
                    menu.scroll = ScrollHandle::new();
                    return;
                }
                Some(item.id.clone())
            }
            MenuEvent::Dismiss => None,
        };
        if let Some(menu) = self.0.take() {
            if menu.focus.is_focused(window) {
                if let Some(previous) = menu.previous {
                    window.focus(&previous, cx);
                } else {
                    window.blur(cx);
                }
            }
            let _ = menu.answer.send(choice);
        }
    }
}

impl Render for Popup {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(menu) = &self.0 else {
            return gpui::Empty.into_any_element();
        };
        let mut items = Vec::new();
        let rows = match menu.submenu {
            Some(i) => {
                items.push(FittedItem {
                    id: "menu-back".into(),
                    label: menu.items[i].title.clone().into(),
                    verbatim: menu.verbatim,
                    icon: Some(Icon::ChevronLeft),
                    submenu: Submenu::Back,
                    ..Default::default()
                });
                &menu.items[i].children
            }
            None => &menu.items,
        };
        let mut separated = false;
        for item in rows {
            if item.separator {
                separated = true;
                continue;
            }
            items.push(FittedItem {
                id: format!("menu-item:{}", item.id).into(),
                label: item.title.clone().into(),
                verbatim: menu.verbatim,
                checked: item.checked,
                separated: std::mem::take(&mut separated),
                icon: item.symbol.as_deref().and_then(Icon::from_symbol),
                swatch: item.swatch.map(ardia_theme::RgbaColor::hex),
                submenu: if item.children.is_empty() {
                    Submenu::None
                } else {
                    Submenu::Open
                },
                state: ItemState {
                    disabled: !item.enabled,
                    destructive: item.id == "delete",
                },
                ..Default::default()
            });
        }
        let popup = cx.weak_entity();
        let surface = Surface {
            p: menu.p,
            viewport: window.viewport_size(),
            trigger: menu.trigger,
            focus: &menu.focus,
            scroll: &menu.scroll,
            active: menu.active,
            priority: 4,
        };
        render_surface(
            surface,
            "fitted-popup".into(),
            256.,
            items,
            move |event, window, cx| {
                let _ = popup.update(cx, |popup, cx| popup.handle(event, window, cx));
            },
        )
    }
}
