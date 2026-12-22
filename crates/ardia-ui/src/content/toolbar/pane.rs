use ardia_state::BrowserState;
use ardia_state::tabs::{SecurityState, Tab};
use ardia_state::windows::Popover;
use ardia_theme::layout::toolbar;
use gpui::{AnyElement, MouseButton, SharedString, div, prelude::*};

use super::{
    Bar, FIELD_TEXT_LEFT, FieldButtons, LOCK_GAP, LOCK_LEFT, LOCK_WIDTH, ToolbarInk, ToolbarPlan,
    capture_icon, capture_tooltip, insecure, pane_owns_incognito,
};
use crate::content::toolbar_menus::PaneMenu;
use crate::host_data::MediaCapture;
use crate::msg::{MenuTarget, Msg};
use crate::primitives::a11y::Accessible;
use crate::primitives::controls::IconButton;
use crate::primitives::icons::{Icon, icon};
use crate::scale::px;
use crate::sidebar::header::window_menu;
use crate::window::chrome::Chrome;
use crate::window::layout::{ChromeLayout, Rect};

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PaneBadges {
    incognito: bool,
    warning: bool,
}

impl PaneBadges {
    pub fn new(tab: &Tab, incognito: bool) -> Self {
        Self {
            incognito,
            warning: insecure(tab),
        }
    }

    pub fn width(self) -> f32 {
        (usize::from(self.incognito) + usize::from(self.warning)) as f32 * LOCK_WIDTH
    }

    fn fits(self, width: f32) -> bool {
        width >= toolbar::COMPACT.button + self.width()
    }

    pub(super) fn field_min(self, row: &toolbar::ToolbarRow) -> f32 {
        let leading = if self.incognito || self.warning {
            LOCK_LEFT + self.width() + LOCK_GAP
        } else {
            FIELD_TEXT_LEFT
        };
        leading + row.field_button + ardia_theme::tokens::space::XS
    }

    pub fn bar_height(self, state: &BrowserState, layout: &ChromeLayout, rect: Rect) -> f32 {
        let height = toolbar::row(state.settings.compact_toolbar).height;
        if has_lower_row(layout, rect.y) && self.fits(rect.w) && rect.h >= height {
            height
        } else {
            0.0
        }
    }

    pub(super) fn elements(
        self,
        c: &Chrome,
        tab: &Tab,
        ink: ToolbarInk,
        height: f32,
        left: f32,
        button_radius: f32,
    ) -> impl Iterator<Item = AnyElement> {
        let badge = |id: &'static str, margin: f32, title: &'static str| {
            div()
                .id(id)
                .debug_selector(move || id.into())
                .flex_none()
                .ml(px(margin))
                .w(px(LOCK_WIDTH.min(height)))
                .h(px(height))
                .flex()
                .items_center()
                .justify_center()
                .tooltip(crate::primitives::controls::tooltip(title.into(), c.p))
        };
        let incognito = self.incognito.then(|| {
            badge("url-incognito", left, "Incognito")
                .a11y(crate::primitives::a11y::Role::Group, "Incognito")
                .child(icon(
                    Icon::Incognito,
                    height.min(crate::primitives::tokens::icon_size::L),
                    ink.secondary,
                ))
                .into_any_element()
        });
        let warning = self.warning.then(|| {
            let title = "Connection is not secure";
            let color = if tab.live.security == SecurityState::Dangerous {
                c.p.destructive
            } else {
                ink.secondary
            };
            div()
                .flex_none()
                .ml(px(if self.incognito { 0. } else { left }))
                .child(super::toolbar_popover_button(
                    c,
                    &tab.id,
                    Popover::SiteControls,
                    "url-lock",
                    IconButton::new("url-lock", Icon::LockWarning, c.p)
                        .selector("url-lock")
                        .square(LOCK_WIDTH.min(height), button_radius)
                        .glyph(height.min(crate::primitives::tokens::icon_size::L))
                        .color(color)
                        .fills(ink.hover, ink.pressed)
                        .tooltip(title, c.p),
                ))
                .into_any_element()
        });
        incognito.into_iter().chain(warning)
    }
}

pub fn toolbar_width(
    c: &Chrome,
    left: f32,
    width: f32,
    upper: bool,
    badges: Option<PaneBadges>,
) -> f32 {
    let available = if upper {
        let room = crate::window::caption_buttons::toolbar_corner_room(
            c.layout,
            crate::window::caption_buttons::platform(),
            c.layout.card.w,
        );
        let leading = (c.layout.toolbar_lights_inset() - left).max(0.0);
        (width.min(c.layout.card.w - room - left) - leading).max(0.0)
    } else {
        width
    };
    match badges {
        Some(badges) if !badges.fits(available) => 0.0,
        Some(_) => available.floor(),
        None => available,
    }
}

impl FieldButtons {
    pub(super) fn count(self) -> usize {
        [
            self.page,
            self.split,
            self.site_controls,
            self.reader,
            self.translate,
            self.zoom,
            self.popups,
            self.open_in_app,
        ]
        .into_iter()
        .filter(|visible| *visible)
        .count()
    }

    pub(super) fn hidden_by(self, shown: Self, site_overflow: bool) -> Self {
        Self {
            site_controls: site_overflow || self.site_controls && !shown.site_controls,
            popups: self.popups && !shown.popups,
            page: self.page && !shown.page,
            split: self.split && !shown.split,
            reader: self.reader && !shown.reader,
            translate: self.translate && !shown.translate,
            zoom: self.zoom && !shown.zoom,
            open_in_app: self.open_in_app && !shown.open_in_app,
            lock: false,
        }
    }
}

impl ToolbarPlan {
    pub(super) fn reserve_field(
        &mut self,
        row: &toolbar::ToolbarRow,
        minimum: f32,
        controls: usize,
    ) {
        if self.navigation_left.is_some()
            || (self.items.actions == 0 && !self.items.overflow)
            || self.field_width >= minimum + controls as f32 * row.field_button
        {
            return;
        }
        self.fold_navigation(row, minimum, self.field_left + self.field_width);
    }

    pub(super) fn slide_toggle(&mut self, row: &toolbar::ToolbarRow, drift: f32) {
        let shift = drift.min(row.button_pitch());
        self.field_left -= shift;
        self.field_width += shift;
        self.toggle_end = (self.toggle_end - drift).max(0.0);
    }

    pub(super) fn fold_navigation(&mut self, row: &toolbar::ToolbarRow, minimum: f32, end: f32) {
        let left = if end - self.toggle_end >= minimum + row.button + self.leading_extra {
            self.toggle_end
        } else {
            0.0
        };
        self.navigation_left = Some(left);
        self.field_left = left + row.button + self.leading_extra;
        self.field_width = end - self.field_left;
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PaneOverflow {
    pub folded: Option<MediaCapture>,
    pub buttons: Option<FieldButtons>,
    pub tools: bool,
}

pub(super) fn pane_buttons(
    bar: &Bar,
    tab: &Tab,
    right: f32,
    width: f32,
    overflow: PaneOverflow,
    badges: PaneBadges,
) -> AnyElement {
    let row = bar.row;
    let available = width - badges.width();
    let square = row.button.min(available);
    div()
        .id("toolbar-pane-buttons")
        .on_mouse_down(MouseButton::Right, window_menu::control_press)
        .absolute()
        .right(px(right.min(available - square)))
        .top(px(row.center - square / 2.0))
        .flex()
        .items_center()
        .children(pane_controls(
            bar.c,
            tab,
            PaneControlLook {
                ink: bar.ink,
                square,
                radius: row.button_radius,
                ids: ["toolbar-pane-split", "toolbar-pane-close"],
                source: crate::content::pane_drag::PaneDragSource::Toolbar,
                overflow,
                badges,
            },
        ))
        .into_any_element()
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PaneControlLook {
    pub ink: ToolbarInk,
    pub square: f32,
    pub radius: f32,
    pub ids: [&'static str; 2],
    pub source: crate::content::pane_drag::PaneDragSource,
    pub overflow: PaneOverflow,
    pub badges: PaneBadges,
}

fn toolbar_menu(c: &Chrome, tab: &Tab, folded: bool, overflow: PaneOverflow) -> MenuTarget {
    MenuTarget::PaneToolbar(PaneMenu {
        tab: tab.id.clone(),
        window: c.window.id.clone(),
        split: c.state.split_of(tab.id.as_str()).map(|s| s.id.clone()),
        active: c.is_active(&tab.id),
        anchor: Default::default(),
        history: folded
            .then(|| crate::content::nav_buttons::history_of(c.state, tab, c.host.as_ref())),
        loading: (folded && super::reload_enabled(tab)).then_some(tab.live.loading),
        buttons: FieldButtons {
            site_controls: !tab.shows_new_tab(),
            ..overflow.buttons.unwrap_or_else(|| FieldButtons {
                popups: !crate::site::render::site_page_of(c, tab).popups.is_empty(),
                ..Default::default()
            })
        },
        tools: overflow.tools,
    })
}

pub(super) fn navigation_button(
    bar: &Bar,
    tab: &Tab,
    left: f32,
    overflow: PaneOverflow,
) -> AnyElement {
    let row = bar.row;
    let menu = toolbar_menu(bar.c, tab, true, overflow);
    let emit = bar.c.emit.clone();
    let anchor =
        crate::window::hover_hold::ToolbarPopoverTrigger::new(bar.c, &tab.id, "toolbar-navigation");
    let measured = anchor.clone();
    div()
        .absolute()
        .left(px(left))
        .top(px(row.center - row.button / 2.0))
        .on_mouse_down(MouseButton::Right, window_menu::control_press)
        .on_children_prepainted(move |children, window, _| {
            if let Some(bounds) = children.first() {
                measured.measure(*bounds, window);
            }
        })
        .child(
            IconButton::new("toolbar-navigation", Icon::Ellipsis, bar.c.p)
                .selector("toolbar-navigation")
                .square(row.button, row.button_radius)
                .glyph(toolbar::GLYPH)
                .color(bar.ink.icon)
                .fills(bar.ink.hover, bar.ink.pressed)
                .tooltip("Navigation", bar.c.p)
                .on_click(move |event, window, cx| {
                    let mut menu = menu.clone();
                    if let MenuTarget::PaneToolbar(pane) = &mut menu {
                        pane.anchor = anchor.anchor(event.position());
                    }
                    emit.send(Msg::Menu(Some((menu, event.position()))), window, cx)
                }),
        )
        .into_any_element()
}

pub fn pane_controls(
    c: &Chrome,
    tab: &Tab,
    look: PaneControlLook,
) -> impl Iterator<Item = AnyElement> {
    let ink = look.ink;
    let [split_id, close_id] = look.ids;
    let source = look.source;
    let vertical = c
        .state
        .split_of(tab.id.as_str())
        .is_some_and(|split| split.orientation == ardia_state::model::Orientation::Vertical);
    let folded = look.overflow.folded.is_some();
    let (glyph, title, color): (_, SharedString, _) = match look.overflow.folded {
        Some(capture) if capture.any() => (
            capture_icon(capture.camera, capture.screen),
            format!(
                "Pane Actions ({})",
                capture_tooltip(capture.camera, capture.microphone, capture.screen)
            )
            .into(),
            c.p.destructive,
        ),
        Some(_) => (Icon::Ellipsis, "Pane Actions".into(), ink.icon),
        None if vertical => (Icon::SplitVertical, "Split View".into(), ink.icon),
        None => (Icon::Split, "Split View".into(), ink.icon),
    };
    let glyph_size = toolbar::GLYPH.min(look.square);
    let split_emit = c.emit.clone();
    let menu = if folded
        || look.overflow.buttons.unwrap_or_default() != FieldButtons::default()
        || look.overflow.tools
    {
        toolbar_menu(c, tab, folded, look.overflow)
    } else {
        MenuTarget::SplitPane(tab.id.clone())
    };
    let stale =
        c.ui.menu
            .as_ref()
            .is_some_and(|(open, _)| match (open, &menu) {
                (MenuTarget::PaneToolbar(open), MenuTarget::PaneToolbar(current)) => {
                    open.tab == tab.id && !open.same_items(current)
                }
                (MenuTarget::PaneToolbar(open), _) => open.tab == tab.id,
                (MenuTarget::SplitPane(id), _) => id == &tab.id && open != &menu,
                _ => false,
            });
    let split_selector = tab.id.clone();
    let close_selector = tab.id.clone();
    let (hover, pressed) = (ink.hover, ink.pressed);
    let button = crate::primitives::controls::IconButton::toolbar_surface_on(
        div().when(stale, |button| {
            let emit = c.emit.clone();
            button.on_children_prepainted(move |_, window, cx| {
                emit.defer(Msg::Menu(None), window, cx);
            })
        }),
        split_id,
        title.clone(),
        look.square,
        look.radius,
        false,
        (hover, pressed),
    );
    let anchor = crate::window::hover_hold::ToolbarPopoverTrigger::new(c, &tab.id, split_id);
    let measured = anchor.clone();
    let split = button
        .debug_selector(move || format!("{split_id}:{split_selector}"))
        .tooltip(crate::primitives::controls::tooltip(title, c.p))
        .on_mouse_down(MouseButton::Left, {
            let drag_look = crate::content::pane_drag::PaneButtonLook {
                size: look.square,
                radius: look.radius,
                glyph,
                glyph_size,
                fill: ink.pressed,
                ink: color,
            };
            let tab = tab.id.clone();
            move |event, window, cx| {
                cx.stop_propagation();
                crate::content::pane_drag::press_from(
                    source,
                    tab.clone(),
                    drag_look.clone(),
                    event,
                    window,
                    cx,
                )
            }
        })
        .on_click(move |event, window, cx| {
            cx.stop_propagation();
            if !crate::content::pane_drag::click_allowed(window, cx) {
                return;
            }
            source.note_use();
            let mut menu = menu.clone();
            if let MenuTarget::PaneToolbar(pane) = &mut menu {
                pane.anchor = anchor.anchor(event.position());
            }
            split_emit.send(Msg::Menu(Some((menu, event.position()))), window, cx)
        })
        .child(icon(glyph, glyph_size, color))
        .into_any_element();
    let split = div()
        .flex_none()
        .on_children_prepainted(move |children, window, _| {
            if let Some(bounds) = children.first() {
                measured.measure(*bounds, window);
            }
        })
        .child(split)
        .into_any_element();
    let close = (!folded).then(|| {
        div()
            .flex_none()
            .debug_selector(move || format!("{close_id}:{close_selector}"))
            .child(
                IconButton::new(close_id, Icon::XMark, c.p)
                    .square(look.square, look.radius)
                    .glyph(glyph_size)
                    .weight(crate::icon_picker::symbols::SymbolWeight::Medium)
                    .color(ink.icon)
                    .fills(ink.hover, ink.pressed)
                    .tooltip("Close Pane", c.p)
                    .on_click(c.emit.click(Msg::CloseTab(tab.id.clone()))),
            )
            .into_any_element()
    });
    look.badges
        .elements(c, tab, ink, look.square.min(LOCK_WIDTH), 0.0, look.radius)
        .chain([split])
        .chain(close)
}

pub fn has_lower_row(layout: &ChromeLayout, pane_y: f32) -> bool {
    pane_y > 0.5 && layout.toolbar_row > 0.0
}

pub fn lower_pane_bar(c: &Chrome, tab: &Tab, rect: Rect) -> f32 {
    PaneBadges::new(tab, pane_owns_incognito(c, Some(tab), false))
        .bar_height(c.state, c.layout, rect)
}

pub fn empty_pane_height(
    state: &BrowserState,
    layout: &ChromeLayout,
    rect: Rect,
    tab: Option<&Tab>,
) -> f32 {
    let badges = tab
        .map(|tab| PaneBadges::new(tab, false))
        .unwrap_or_default();
    rect.h - badges.bar_height(state, layout, rect)
}
