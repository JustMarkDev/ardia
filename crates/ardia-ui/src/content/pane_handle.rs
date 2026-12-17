use std::cell::Cell;
use std::rc::Rc;

use ardia_state::model::EffectiveLayout;
use ardia_state::tabs::Tab;
use ardia_state::{BrowserState, TabId};
use ardia_theme::tokens::space;
use gpui::{
    AnyElement, App, DispatchPhase, IntoElement, MouseExitEvent, MouseMoveEvent, ParentElement,
    RenderOnce, SharedString, Styled, Window, canvas, div, prelude::*,
};

use crate::content::pane_drag::PaneDragSource;
use crate::content::toolbar::{
    LOCK_WIDTH, PaneBadges, PaneControlLook, PaneOverflow, ink_for, pane_controls,
    pane_owns_incognito, toolbar_width,
};
use crate::msg::{Emit, Msg};
use crate::primitives::controls::hover_fill_tween;
use crate::primitives::tokens::Tween;
use crate::scale::px;
use crate::window::chrome::Chrome;
use crate::window::layout::Rect;
use crate::window::page_overlays::{HAIRLINE, HudShape, hud_radius};

pub const USES: &str = "split_pane_handle_uses";
pub const HEIGHT: f32 = 30.0;
pub const BUTTON: f32 = 26.0;
pub const TOP: f32 = space::M;
pub const WIDTH: f32 = 2.0 * BUTTON + 2.0 * space::XXS + 2.0 * HAIRLINE;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HandleDrag {
    Idle,
    Own,
    Other,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HandlePane {
    pub toolbarless: bool,
    pub in_split: bool,
    pub pane_bar: bool,
    pub covered: bool,
}

pub fn handle_shown(pane: HandlePane) -> bool {
    pane.toolbarless && pane.in_split && !pane.pane_bar && !pane.covered
}

pub fn handle_visible(hovered: bool, drag: HandleDrag) -> bool {
    match drag {
        HandleDrag::Own => true,
        HandleDrag::Other => false,
        HandleDrag::Idle => hovered,
    }
}

pub fn handle_drag(
    tab: &TabId,
    pane_drag: Option<(&TabId, PaneDragSource)>,
    other_drag: bool,
) -> HandleDrag {
    match pane_drag {
        Some((dragged, PaneDragSource::Handle)) if dragged == tab => HandleDrag::Own,
        Some(_) => HandleDrag::Other,
        None if other_drag => HandleDrag::Other,
        None => HandleDrag::Idle,
    }
}

pub fn pane_at(panes: &[(TabId, Rect)], blocked: Option<Rect>, x: f32, y: f32) -> Option<usize> {
    if blocked.is_some_and(|rect| rect.contains(x, y)) {
        return None;
    }
    panes.iter().position(|(_, rect)| rect.contains(x, y))
}

fn peek_covers(state: &BrowserState, window: &str) -> bool {
    state.shown_peek(window).is_some()
}

pub fn watches(
    state: &BrowserState,
    window: &str,
    layout: EffectiveLayout,
    page_full_screen: bool,
) -> bool {
    layout == EffectiveLayout::ArcSidebar
        && !page_full_screen
        && !peek_covers(state, window)
        && state
            .active_tab(window)
            .is_some_and(|tab| state.split_of(tab.id.as_str()).is_some())
}

pub fn pane_handles(
    c: &Chrome,
    panes: &[(TabId, Rect)],
    page: Rect,
    hovered: Option<&TabId>,
) -> Option<AnyElement> {
    let window = c.window.id.as_str();
    let toolbarless = c.layout.layout == EffectiveLayout::ArcSidebar;
    let covered = peek_covers(c.state, window);
    let in_split = panes.len() > 1;
    let plate = crate::window::caption_buttons::page_corner_plate(c.layout)
        .map(|plate| Rect::new(plate.x - page.x, plate.y - page.y, plate.w, plate.h));
    let mut handles = Vec::new();
    let mut overflow = Vec::new();
    for (id, rect) in panes {
        let Some(tab) = c.state.tab(id.as_str()) else {
            continue;
        };
        let upper = rect.y <= 0.5;
        let pane_bar = if upper {
            !toolbarless && c.layout.toolbar_row > 0.0 && !c.layout.custom_bar
        } else {
            crate::content::toolbar::has_lower_row(c.layout, rect.y)
        };
        if handle_shown(HandlePane {
            toolbarless,
            in_split,
            pane_bar,
            covered,
        }) {
            if let Some(handle) = pane_handle(c, tab, *rect, plate, None) {
                handles.push((id.clone(), handle));
            }
        } else if pane_bar && in_split && !covered {
            let badges = PaneBadges::new(
                tab,
                pane_owns_incognito(c, Some(tab), upper && rect.x <= 0.5),
            );
            let fits = if upper {
                toolbar_width(c, rect.x, rect.w, true, Some(badges)) > 0.0
            } else {
                badges.bar_height(c.state, c.layout, *rect) > 0.0
            };
            if !fits {
                overflow.extend(pane_handle(c, tab, *rect, plate, Some(badges)));
            }
        }
    }
    if handles.is_empty() {
        return (!overflow.is_empty()).then(|| {
            div()
                .absolute()
                .inset_0()
                .children(overflow)
                .into_any_element()
        });
    }
    let watched = panes
        .iter()
        .map(|(tab, rect)| {
            (
                tab.clone(),
                Rect::new(page.x + rect.x, page.y + rect.y, rect.w, rect.h),
            )
        })
        .collect();
    Some(
        PaneHandles {
            window_key: window.to_owned(),
            emit: c.emit.clone(),
            watched,
            blocked: c.layout.peek,
            hovered: hovered.cloned(),
            handles,
            overflow,
        }
        .into_any_element(),
    )
}

fn pane_handle(
    c: &Chrome,
    tab: &Tab,
    mut rect: Rect,
    plate: Option<Rect>,
    overflow: Option<PaneBadges>,
) -> Option<AnyElement> {
    let badges = overflow.unwrap_or_default();
    let buttons = if overflow.is_some() { 1.0 } else { 2.0 };
    let span = buttons * BUTTON + badges.width();
    let border = 2.0 * HAIRLINE;
    let mut width = rect.w.min(span + 2.0 * space::XXS + border);
    let mut edge = crate::window::caption_buttons::top_below_corner_plate(
        plate,
        rect.x + (rect.w - width) / 2.0,
        width,
        rect.y,
    );
    if let Some(plate) = plate
        && edge > rect.y
        && plate.x > rect.x
        && rect.bottom() - edge < HEIGHT.min(plate.x - rect.x)
    {
        rect.w = plate.x - rect.x;
        width = width.min(rect.w);
        edge = rect.y;
    }
    let room = rect.bottom() - edge;
    if width <= border || room <= border {
        return None;
    }
    let stacked = width < span + border && room > width;
    let height = room.min(if stacked {
        span + HEIGHT - BUTTON
    } else {
        HEIGHT
    });
    if stacked {
        width = width.min(WIDTH - BUTTON);
    }
    let (along, across) = if stacked {
        (height, width)
    } else {
        (width, height)
    };
    let inner = along - border;
    let equal = inner / (buttons + badges.width() / LOCK_WIDTH);
    let square = BUTTON
        .min(across - border)
        .min(equal.max((inner - badges.width()) / buttons));
    let diameter = HEIGHT.min(width).min(height);
    let controls = pane_controls(
        c,
        tab,
        PaneControlLook {
            ink: ink_for(c, None),
            square,
            radius: square / 2.0,
            ids: ["pane-handle-split", "pane-handle-close"],
            source: PaneDragSource::Handle,
            overflow: PaneOverflow {
                folded: overflow.map(|_| c.host.media_access(&tab.id)),
                ..Default::default()
            },
            badges,
        },
    );
    let selector = tab.id.clone();
    let handle = div()
        .absolute()
        .left(px(rect.x))
        .top(px(rect.y))
        .w(px(rect.w))
        .h(px(rect.h))
        .pt(px(edge - rect.y + TOP.min(room - height)))
        .overflow_hidden()
        .flex()
        .justify_center()
        .child(
            c.p.control_panel(
                SharedString::from(format!("pane-handle:{}", tab.id)),
                hud_radius(HudShape::Capsule, diameter),
            )
            .debug_selector(move || format!("pane-handle:{selector}"))
            .w(px(width))
            .h(px(height))
            .flex_none()
            .flex()
            .when(stacked, |this| this.flex_col())
            .justify_center()
            .items_center()
            .children(controls),
        );
    Some(handle.into_any_element())
}

#[derive(IntoElement)]
pub struct PaneHandles {
    window_key: String,
    emit: Emit,
    watched: Vec<(TabId, Rect)>,
    blocked: Option<Rect>,
    hovered: Option<TabId>,
    handles: Vec<(TabId, AnyElement)>,
    overflow: Vec<AnyElement>,
}

impl RenderOnce for PaneHandles {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let pane_drag = crate::content::pane_drag::current(window, cx);
        let other_drag = cx.has_active_drag()
            || crate::sidebar::drag::live_drag(&self.window_key).is_some()
            || crate::content::split_view::strip_drag(&self.window_key).is_some();
        let hovered = self.hovered;
        let reported = hovered
            .as_ref()
            .and_then(|tab| self.watched.iter().position(|(watched, _)| watched == tab));
        let now = crate::sidebar::motion_clock::now();
        let mut fading = false;
        let mut shown = Vec::new();
        for (tab, handle) in self.handles {
            let drag = handle_drag(
                &tab,
                pane_drag.as_ref().map(|drag| (&drag.tab, drag.source)),
                other_drag,
            );
            let visible = handle_visible(hovered.as_ref() == Some(&tab), drag);
            let key = SharedString::from(format!("pane-handle-fade:{tab}"));
            let fade = window.use_keyed_state(key, cx, |_, _| Tween::at(0.0));
            let instant = drag == HandleDrag::Other || !crate::content::split_view::animates();
            let opacity = fade.update(cx, |fade, _| {
                hover_fill_tween(fade, visible, instant, now);
                fading |= fade.running(now);
                fade.value(now)
            });
            if visible || opacity > 0.0 {
                shown.push(div().absolute().size_full().opacity(opacity).child(handle));
            }
        }
        if fading {
            window.request_animation_frame();
        }
        div()
            .absolute()
            .left_0()
            .top_0()
            .size_full()
            .children(self.overflow)
            .children(shown)
            .child(hover_watch(self.emit, self.watched, self.blocked, reported))
    }
}

fn hover_watch(
    emit: Emit,
    panes: Vec<(TabId, Rect)>,
    blocked: Option<Rect>,
    reported: Option<usize>,
) -> AnyElement {
    canvas(
        |_, _, _| {},
        move |_, _, window, _| {
            let last = Rc::new(Cell::new(reported));
            let moved = (emit.clone(), Rc::clone(&last));
            window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                if phase != DispatchPhase::Capture {
                    return;
                }
                let (x, y) = crate::scale::logical_point(event.position);
                let over = pane_at(&panes, blocked, x, y);
                if over == moved.1.get() {
                    return;
                }
                moved.1.set(over);
                let tab = over
                    .and_then(|index| panes.get(index))
                    .map(|(tab, _)| tab.clone());
                moved.0.send(Msg::PaneHover(tab), window, cx);
            });
            let exited = (emit, last);
            window.on_mouse_event(move |_: &MouseExitEvent, phase, window, cx| {
                if phase == DispatchPhase::Capture && exited.1.get().is_some() {
                    exited.1.set(None);
                    exited.0.send(Msg::PaneHover(None), window, cx);
                }
            });
        },
    )
    .absolute()
    .size_0()
    .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn eligible() -> HandlePane {
        HandlePane {
            toolbarless: true,
            in_split: true,
            pane_bar: false,
            covered: false,
        }
    }

    #[test]
    fn only_a_toolbarless_uncovered_split_pane_gets_a_handle() {
        assert!(handle_shown(eligible()));
        for pane in [
            HandlePane {
                toolbarless: false,
                ..eligible()
            },
            HandlePane {
                in_split: false,
                ..eligible()
            },
            HandlePane {
                pane_bar: true,
                ..eligible()
            },
            HandlePane {
                covered: true,
                ..eligible()
            },
        ] {
            assert!(!handle_shown(pane), "{pane:?}");
        }
    }

    #[test]
    fn the_handle_follows_hover_holds_through_its_own_drag_and_hides_for_any_other() {
        assert!(handle_visible(true, HandleDrag::Idle));
        assert!(!handle_visible(false, HandleDrag::Idle));
        assert!(handle_visible(false, HandleDrag::Own));
        assert!(!handle_visible(true, HandleDrag::Other));
    }

    #[test]
    fn only_a_drag_the_handle_started_for_its_own_pane_counts_as_its_own() {
        let a = TabId::new("a");
        let b = TabId::new("b");
        assert_eq!(handle_drag(&a, None, false), HandleDrag::Idle);
        assert_eq!(handle_drag(&a, None, true), HandleDrag::Other);
        assert_eq!(
            handle_drag(&a, Some((&a, PaneDragSource::Handle)), false),
            HandleDrag::Own
        );
        assert_eq!(
            handle_drag(&a, Some((&a, PaneDragSource::Toolbar)), false),
            HandleDrag::Other
        );
        assert_eq!(
            handle_drag(&a, Some((&b, PaneDragSource::Handle)), false),
            HandleDrag::Other
        );
    }

    #[test]
    fn the_pointer_picks_the_pane_under_it_unless_the_floating_sidebar_covers_it() {
        let panes = vec![
            (TabId::new("a"), Rect::new(0.0, 0.0, 400.0, 600.0)),
            (TabId::new("b"), Rect::new(408.0, 0.0, 400.0, 600.0)),
        ];
        assert_eq!(pane_at(&panes, None, 100.0, 100.0), Some(0));
        assert_eq!(pane_at(&panes, None, 500.0, 100.0), Some(1));
        assert_eq!(pane_at(&panes, None, 404.0, 100.0), None);
        let sidebar = Some(Rect::new(0.0, 0.0, 240.0, 600.0));
        assert_eq!(pane_at(&panes, sidebar, 100.0, 100.0), None);
        assert_eq!(pane_at(&panes, sidebar, 300.0, 100.0), Some(0));
    }
}
