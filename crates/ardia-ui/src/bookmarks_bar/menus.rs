use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use crate::primitives::a11y::{Accessible, Role};
use crate::primitives::cover_probe::CoverProbe;
use crate::scale::px;
use crate::sidebar::motion_clock;
use ardia_state::BookmarkId;
use ardia_state::bookmarks::{BookmarkNode, BookmarkTree};
use gpui::{
    AnyElement, AnyWindowHandle, App, AsyncApp, IntoElement, MouseButton, ParentElement,
    SharedString, Styled, Window, anchored, deferred, div, point, prelude::*,
};

use super::fit::{self, ItemHit, Spot, ZoneItem};
use super::{
    BarCtx, BarDrag, FOLDER_MANY, MenuListCache, Panel, chip_icon, measure, open_bookmark_url,
    open_mode_for, panel_key,
};
use crate::pages::bookmarks::edits;
use crate::pages::bookmarks::open::OpenAll;
use crate::primitives::virtual_list::{self, VirtualItem, virtual_list};

crate::window::forget::window_state! {
    static PANEL_OPENED: std::collections::HashMap<String, Option<std::time::Instant>> where |key: &String, window: &str| crate::window::forget::owns_after(key, "bookmark-folder:", window);
}

fn row_key(level: usize, id: &BookmarkId) -> String {
    format!("row:{level}:{id}")
}

fn row_level(key: &str) -> Option<usize> {
    key.strip_prefix("row:")?.split(':').next()?.parse().ok()
}

fn open_child_bounds(ui: &super::BarUi, level: usize) -> Option<gpui::Bounds<gpui::Pixels>> {
    ui.panels
        .iter()
        .any(|panel| panel.level == level + 1)
        .then(|| ui.bounds.get(&format!("menu:{}", level + 1)).copied())
        .flatten()
}

fn enter_panel_hover(ui: &mut super::BarUi, panel_level: usize) {
    if panel_level == 0 {
        return;
    }
    if ui.aim_hold.is_some_and(|(level, _, _)| level < panel_level) {
        ui.aim_hold = None;
    }
    if ui.aim_from.is_some_and(|(level, _)| level < panel_level) {
        ui.aim_from = None;
    }
    let hovering_in_or_above = ui
        .hovered_row
        .as_deref()
        .and_then(row_level)
        .is_some_and(|level| level >= panel_level);
    if !hovering_in_or_above {
        ui.hover_generation += 1;
    }
}

fn inside_any_panel(ctx: &BarCtx, cx: &App, at: gpui::Point<gpui::Pixels>) -> bool {
    let ui = ctx.ui.read(cx);
    ui.panels.iter().any(|panel| {
        ui.bounds
            .get(&format!("menu:{}", panel.level))
            .is_some_and(|b| b.contains(&at))
    })
}

const SUBMENU_AIM_HOLD: Duration = Duration::from_millis(300);

fn submenu_aim_remaining(
    aim_hold: Option<(usize, gpui::Point<gpui::Pixels>, std::time::Instant)>,
    level: usize,
    child_bounds: Option<gpui::Bounds<gpui::Pixels>>,
    pointer: gpui::Point<gpui::Pixels>,
    now: std::time::Instant,
) -> Option<Duration> {
    let (Some((held_level, exit, at)), Some(target)) = (aim_hold, child_bounds) else {
        return None;
    };
    let elapsed = now.saturating_duration_since(at);
    if held_level != level || elapsed >= SUBMENU_AIM_HOLD {
        return None;
    }
    matches!(
        crate::sidebar::hover_card::card_reach(target, exit, pointer),
        crate::sidebar::hover_card::CardReach::Aiming
            | crate::sidebar::hover_card::CardReach::Covered
    )
    .then(|| SUBMENU_AIM_HOLD.saturating_sub(elapsed))
}

fn plan_hover_delay(
    ui: &mut super::BarUi,
    level: usize,
    id: &BookmarkId,
    pointer: gpui::Point<gpui::Pixels>,
    now: std::time::Instant,
) -> Duration {
    let same_open_child = ui
        .panels
        .iter()
        .any(|panel| panel.level == level + 1 && panel.parent == *id);
    let child_bounds = (!same_open_child)
        .then(|| open_child_bounds(ui, level))
        .flatten();
    if same_open_child {
        ui.aim_from = Some((level, pointer));
        ui.aim_hold = None;
    } else if child_bounds.is_some()
        && ui.aim_hold.is_none_or(|(l, _, _)| l != level)
        && let Some((from_level, exit)) = ui.aim_from
        && from_level == level
    {
        ui.aim_from = None;
        ui.aim_hold = Some((level, exit, now));
    }
    if let Some(remaining) = submenu_aim_remaining(ui.aim_hold, level, child_bounds, pointer, now) {
        remaining
    } else {
        ui.aim_hold = None;
        Duration::from_millis(fit::HOVER_OPEN_MS)
    }
}

fn should_release_aim_hold(
    ui: &mut super::BarUi,
    level: usize,
    pointer: gpui::Point<gpui::Pixels>,
    now: std::time::Instant,
) -> bool {
    let Some((held_level, _, at)) = ui.aim_hold else {
        return false;
    };
    if held_level == level && now.saturating_duration_since(at) >= SUBMENU_AIM_HOLD {
        return false;
    }
    let child_bounds = open_child_bounds(ui, level);
    if submenu_aim_remaining(ui.aim_hold, level, child_bounds, pointer, now).is_some() {
        false
    } else {
        ui.aim_hold = None;
        true
    }
}

fn hover_row(
    ctx: &BarCtx,
    level: usize,
    id: &BookmarkId,
    folder: bool,
    pointer: gpui::Point<gpui::Pixels>,
    cx: &mut App,
) {
    let now = motion_clock::now();
    let (generation, delay) = ctx.ui.update(cx, |ui, _| {
        ui.hover_generation += 1;
        ui.hovered_row = Some(row_key(level, id));
        let delay = plan_hover_delay(ui, level, id, pointer, now);
        (ui.hover_generation, delay)
    });
    if ctx.ui.read(cx).dragging.is_some() {
        return;
    }
    let ui = ctx.ui.clone();
    let id = id.clone();
    cx.spawn(async move |cx: &mut AsyncApp| {
        cx.background_executor().timer(delay).await;
        ui.update(cx, |ui, cx| {
            if ui.hover_generation != generation
                || !ui.panels.iter().any(|panel| panel.level == level)
            {
                return;
            }
            ui.aim_hold = None;
            if folder {
                if let Some(anchor) = ui.rect(&row_key(level, &id)) {
                    ui.open_panel(
                        Panel {
                            key: panel_key(&id, 0),
                            parent: id.clone(),
                            from: 0,
                            anchor,
                            level: level + 1,
                        },
                        false,
                    );
                    ui.aim_from = Some((level, pointer));
                }
            } else {
                ui.close_above(level);
            }
            cx.notify();
        });
    })
    .detach();
}

fn open_child(
    ctx: &BarCtx,
    level: usize,
    id: &BookmarkId,
    pointer: gpui::Point<gpui::Pixels>,
    cx: &mut App,
) {
    ctx.ui.update(cx, |ui, cx| {
        if let Some(anchor) = ui.rect(&row_key(level, id)) {
            ui.open_panel(
                Panel {
                    key: panel_key(id, 0),
                    parent: id.clone(),
                    from: 0,
                    anchor,
                    level: level + 1,
                },
                false,
            );
            ui.aim_from = Some((level, pointer));
            cx.notify();
        }
    });
}

fn track_panel(
    ctx: &BarCtx,
    panel: &Panel,
    ids: &[BookmarkId],
    inside: bool,
    at: gpui::Point<gpui::Pixels>,
    dragged: Option<&BookmarkId>,
    cx: &mut App,
) {
    let Some(tree) = ctx.tree() else {
        return;
    };
    if !inside {
        let mine = match &ctx.ui.read(cx).spot {
            Some(Spot::Slot { parent, .. }) => parent == &panel.parent,
            Some(Spot::Into(id)) => ids.contains(id),
            None => false,
        };
        if mine {
            super::set_spot(ctx, None, dragged.cloned(), panel.level + 1, cx);
        }
        return;
    }
    let y = crate::scale::points(at.y);
    let items: Vec<ZoneItem> = {
        let ui = ctx.ui.read(cx);
        ids.iter()
            .filter_map(|id| {
                let rect = ui.rect(&row_key(panel.level, id))?;
                Some(ZoneItem {
                    id: id.clone(),
                    start: rect.y,
                    size: rect.h,
                    folder: matches!(tree.get(id.as_str()), Some(BookmarkNode::Folder { .. })),
                })
            })
            .collect()
    };
    let next = match fit::zone_hit(&items, y, dragged, 0.0) {
        ItemHit::Into(id) if !dragged.is_some_and(|d| fit::is_within(&tree, &id, d)) => {
            Some(Spot::Into(id))
        }
        ItemHit::Into(_) => None,
        ItemHit::Slot(slot) => Some(Spot::Slot {
            parent: panel.parent.clone(),
            slot: panel.from + slot,
        }),
    };
    super::set_spot(ctx, next, dragged.cloned(), panel.level + 1, cx);
}

#[allow(clippy::too_many_arguments)]
fn menu_row(
    ctx: &BarCtx,
    panel: &Panel,
    tree: &BookmarkTree,
    id: &BookmarkId,
    open: bool,
    ring: bool,
    line_above: bool,
    motion: RowMotion,
    window_handle: AnyWindowHandle,
) -> Option<AnyElement> {
    let p = ctx.p;
    let node = tree.get(id.as_str())?;
    let title = node.label().to_owned();
    let (folder, url, favicon) = match node {
        BookmarkNode::Url { url, favicon, .. } => (
            false,
            Some(url.clone()),
            Some(super::bookmark_favicon(
                ctx.host.as_ref(),
                &ctx.profile,
                url,
                favicon.as_deref(),
                &title,
            )),
        ),
        BookmarkNode::Folder { .. } => (true, None, None),
    };
    let level = panel.level;
    let key = row_key(level, id);
    let drag = BarDrag {
        ui: ctx.ui.clone(),
        since: motion_clock::now(),
        id: id.clone(),
        title: SharedString::from(title.clone()),
        favicon: favicon.clone(),
        folder,
        host: ctx.host.clone(),
        width: fit::MENU_WIDTH - fit::ROW_INSET * 2.0,
        p,
    };
    let hover = ctx.clone();
    let click = ctx.clone();
    let middle = ctx.clone();
    let menu = ctx.clone();
    let (hover_id, click_id, menu_id) = (id.clone(), id.clone(), id.clone());
    let (click_url, middle_url) = (url.clone(), url.clone());
    let selector = format!("bookmark-folder-row:{title}");
    let tip = url;
    let row = div()
        .id(SharedString::from(key.clone()))
        .a11y(Role::MenuItem, title.clone())
        .relative()
        .h(px(fit::MENU_ROW))
        .top(px(motion.offset))
        .when(motion.hidden, |this| this.opacity(0.))
        .px(px(fit::ROW_PADDING))
        .rounded(px(fit::ROW_RADIUS))
        .flex()
        .items_center()
        .gap(px(fit::ICON_GAP))
        .cursor_pointer()
        .debug_selector(move || selector)
        .when(open || ring, |this| this.bg(p.menu_hover))
        .when(!open && !ring, |this| {
            this.hover(move |style| style.bg(p.menu_hover))
                .active(move |style| style.bg(p.popover_row_pressed))
        })
        .when(ring, |this| {
            this.border(px(fit::DROP_RING)).border_color(p.accent)
        })
        .on_hover({
            let hover = hover.clone();
            let hover_id = hover_id.clone();
            move |hovered, window, cx| {
                if *hovered {
                    hover_row(
                        &hover,
                        level,
                        &hover_id,
                        folder,
                        window.mouse_position(),
                        cx,
                    );
                } else {
                    let left = row_key(level, &hover_id);
                    hover.ui.update(cx, |ui, _| {
                        if ui.hovered_row.as_deref() == Some(left.as_str()) {
                            ui.hovered_row = None;
                            ui.hover_generation += 1;
                        }
                    });
                }
            }
        })
        .on_mouse_move(move |event, _, cx| {
            let row_k = row_key(level, &hover_id);
            let now = motion_clock::now();
            let release = hover.ui.update(cx, |ui, _| {
                if open {
                    ui.aim_from = Some((level, event.position));
                    ui.aim_hold = None;
                    return false;
                }
                if ui.hovered_row.as_deref() != Some(row_k.as_str()) {
                    return false;
                }
                should_release_aim_hold(ui, level, event.position, now)
            });
            if release {
                hover_row(&hover, level, &hover_id, folder, event.position, cx);
            }
        })
        .on_click(move |event, window, cx| {
            if folder {
                open_child(&click, level, &click_id, window.mouse_position(), cx);
                return;
            }
            let Some(url) = click_url.as_deref() else {
                return;
            };
            let mode = open_mode_for(event.modifiers(), false);
            if mode != crate::pages::bookmarks::open::OpenMode::Background {
                click.ui.update(cx, |ui, cx| {
                    ui.close_all(false);
                    cx.notify();
                });
            }
            open_bookmark_url(&click.host, &click.window, url, mode);
        })
        .on_mouse_down(MouseButton::Middle, move |event, _, _| {
            if let Some(url) = middle_url.as_deref() {
                open_bookmark_url(
                    &middle.host,
                    &middle.window,
                    url,
                    open_mode_for(event.modifiers, true),
                );
            }
        })
        .on_mouse_down(MouseButton::Right, move |_, _, cx| {
            cx.stop_propagation();
            super::open_bar_menu(&menu, Some(menu_id.clone()), window_handle, cx);
        })
        .on_drag(drag, |drag, _, _, cx| cx.new(|_| drag.restarted()))
        .child(
            div()
                .size(px(fit::ICON_SLOT))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .child(chip_icon(
                    ctx.host.as_ref(),
                    favicon.as_ref(),
                    folder,
                    &p,
                    p.icon,
                    fit::MENU_FAVICON,
                    fit::PANEL_ICON,
                    fit::ICON_SLOT,
                )),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_size(px(crate::primitives::tokens::type_size::body()))
                .text_color(p.text)
                .child(title),
        )
        .when(folder, |this| {
            this.child(
                div()
                    .size(px(fit::MENU_CHEVRON_BOX))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(super::sf_semibold(
                        ctx.host.as_ref(),
                        "chevron.right",
                        10.,
                        fit::MENU_CHEVRON_BOX,
                        p.text_secondary,
                    )),
            )
        })
        .when_some(tip, |this, tip| {
            this.tooltip(crate::primitives::controls::tooltip(tip.into(), &p))
        })
        .when(line_above, |this| {
            this.child(
                div()
                    .absolute()
                    .left(px(fit::ROW_PADDING))
                    .right(px(fit::ROW_PADDING))
                    .top(px(motion.line_top - fit::DROP_LINE / 2.))
                    .h(px(fit::DROP_LINE))
                    .rounded(px(1.))
                    .bg(p.accent),
            )
        });
    Some(
        div()
            .relative()
            .flex_none()
            .mx(px(fit::ROW_INSET))
            .child(measure(&ctx.ui, key))
            .child(row)
            .into_any_element(),
    )
}

fn menu_material(p: &crate::look::Palette) -> [AnyElement; 2] {
    crate::primitives::controls::popover_material(ardia_theme::layout::panel::RADIUS, p)
}

pub const MENU_SCALE_FROM: f32 = crate::primitives::appear::SHRUNK;

pub fn menu_scale(progress: f32) -> f32 {
    MENU_SCALE_FROM + (1.0 - MENU_SCALE_FROM) * progress
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct RowMotion {
    pub offset: f32,
    pub hidden: bool,
    pub line_top: f32,
}

fn action_row(
    ctx: &BarCtx,
    id: &'static str,
    glyph: &'static str,
    title: String,
    disabled: bool,
    run: impl Fn(&mut App) + 'static,
) -> AnyElement {
    let p = ctx.p;
    let closer = ctx.clone();
    let selector = format!("bookmark-folder-action:{title}");
    div()
        .id(id)
        .a11y(Role::MenuItem, title.clone())
        .aria_disabled(disabled)
        .h(px(fit::MENU_ROW))
        .mx(px(fit::ROW_INSET))
        .px(px(fit::ROW_PADDING))
        .rounded(px(fit::ROW_RADIUS))
        .flex()
        .items_center()
        .gap(px(fit::ICON_GAP))
        .debug_selector(move || selector)
        .when(disabled, |this| this.opacity(0.4))
        .when(!disabled, |this| {
            this.cursor_pointer()
                .hover(move |style| style.bg(p.menu_hover))
                .active(move |style| style.bg(p.popover_row_pressed))
                .on_click(move |_, _, cx| {
                    closer.ui.update(cx, |ui, cx| {
                        ui.close_all(false);
                        cx.notify();
                    });
                    run(cx);
                })
        })
        .child(
            div()
                .size(px(fit::ICON_SLOT))
                .flex()
                .items_center()
                .justify_center()
                .child(super::sf(
                    ctx.host.as_ref(),
                    glyph,
                    fit::PANEL_ICON,
                    fit::ICON_SLOT,
                    p.icon,
                )),
        )
        .child(
            div()
                .flex_1()
                .truncate()
                .text_size(px(crate::primitives::tokens::type_size::body()))
                .text_color(p.text)
                .child(title),
        )
        .into_any_element()
}

pub fn render_panels(
    ctx: &BarCtx,
    tree: &Arc<BookmarkTree>,
    layer: fit::Rect,
    window_handle: AnyWindowHandle,
    window: &mut Window,
    cx: &mut App,
) -> Vec<AnyElement> {
    let now = motion_clock::now();
    let close_ms = crate::primitives::tokens::duration::FAST;
    let open_ms = crate::primitives::tokens::duration::BASE;
    ctx.ui.update(cx, |ui, _| {
        ui.closing
            .retain(|(_, since)| now.saturating_duration_since(*since) < close_ms)
    });
    let ui = ctx.ui.read(cx);
    let panels = ui.panels.clone();
    let appear = ui.appear.clone();
    let closing = ui.closing.clone();
    let spot = ui.spot.clone();
    let p = ctx.p;
    let mut out = Vec::new();
    let mut animating = !closing.is_empty();
    let shown: Vec<(Panel, bool)> = closing
        .iter()
        .map(|(panel, _)| (panel.clone(), true))
        .chain(panels.iter().map(|panel| (panel.clone(), false)))
        .collect();
    for (panel, fading) in &shown {
        let progress = if *fading {
            let since = closing
                .iter()
                .find(|(p, _)| super::appear_key(p) == super::appear_key(panel))
                .map(|(_, at)| *at)
                .unwrap_or(now);
            1.0 - crate::primitives::tokens::Curve::Exit.ease(
                (now.saturating_duration_since(since).as_secs_f32() / close_ms.as_secs_f32())
                    .min(1.0),
            )
        } else {
            let since = appear
                .get(&super::appear_key(panel))
                .copied()
                .unwrap_or(now - open_ms);
            let t = (now.saturating_duration_since(since).as_secs_f32() / open_ms.as_secs_f32())
                .min(1.0);
            if t < 1.0 {
                animating = true;
            }
            crate::primitives::tokens::Curve::Enter.ease(t)
        };
        let scroll_key = format!(
            "bookmark-folder:{}:{}",
            ctx.window,
            super::appear_key(panel)
        );
        let (ids, revision) = ctx.ui.update(cx, |ui, _| {
            if let Some(cached) = ui.menu_lists.get(&scroll_key)
                && Arc::ptr_eq(&cached.tree, tree)
                && cached.parent == panel.parent
                && cached.from == panel.from
            {
                return (Rc::clone(&cached.ids), cached.revision);
            }
            let ids: Rc<[BookmarkId]> = tree
                .children(panel.parent.as_str())
                .iter()
                .skip(panel.from)
                .cloned()
                .collect();
            let revision = virtual_list::next_revision();
            ui.menu_lists.insert(
                scroll_key.clone(),
                MenuListCache {
                    tree: Arc::clone(tree),
                    parent: panel.parent.clone(),
                    from: panel.from,
                    ids: Rc::clone(&ids),
                    revision,
                },
            );
            (ids, revision)
        });
        let height = ctx
            .ui
            .read(cx)
            .rect(&format!("menu:{}", panel.level))
            .map(|r| r.h);
        let (x, y, max_height) =
            fit::place_menu(panel.anchor, panel.level, layer, fit::MENU_WIDTH, height);
        let child_open = panels
            .iter()
            .find(|p| p.level == panel.level + 1)
            .map(|p| p.parent.clone());
        let line_slot = match &spot {
            Some(Spot::Slot { parent, slot }) if parent == &panel.parent => {
                Some(slot.saturating_sub(panel.from))
            }
            _ => None,
        };
        let into = match &spot {
            Some(Spot::Into(id)) => Some(id.clone()),
            _ => None,
        };
        let has_links = panel.from == 0 && edits::folder_has_links(tree, panel.parent.as_str());
        let footer_room = if !has_links {
            0.0
        } else {
            fit::FOOTER_ROWS as f32 * fit::MENU_ROW + fit::ROW_INSET * 2.0
        };
        let dragging = ctx
            .ui
            .read(cx)
            .dragging
            .clone()
            .filter(|_| cx.has_active_drag());
        let dragged_at = dragging
            .as_ref()
            .and_then(|d| ids.iter().position(|id| id == d));
        let offsets = if cx.has_active_drag() && !*fading {
            fit::room_offsets(ids.len(), dragged_at, line_slot, fit::MENU_ROW)
        } else {
            vec![0.0; ids.len()]
        };
        let line_row =
            line_slot.and_then(|slot| (slot..ids.len()).find(|i| Some(*i) != dragged_at));
        let (slid, sliding) = ctx.ui.update(cx, |ui, _| {
            let mut sliding = false;
            let slid: Vec<f32> = ids
                .iter()
                .zip(&offsets)
                .map(|(id, offset)| {
                    let slide = ui
                        .slides
                        .entry(row_key(panel.level, id))
                        .or_insert_with(|| fit::Slide::at(*offset, now));
                    slide.retarget(*offset, now);
                    sliding |= slide.running(now);
                    slide.value(now)
                })
                .collect();
            (slid, sliding)
        });
        animating |= sliding;
        let opened_at = appear.get(&super::appear_key(panel)).copied();
        if opened_at.is_some()
            && PANEL_OPENED.with(|seen| {
                seen.borrow_mut().insert(scroll_key.clone(), opened_at) != Some(opened_at)
            })
        {
            virtual_list::forget(&scroll_key);
        }
        let scroll = virtual_list::scroll_handle(scroll_key.clone());
        let rows = virtual_list(scroll_key, &scroll)
            .items_with(revision, ids.len(), |index| {
                VirtualItem::new(
                    SharedString::from(ids[index].as_str().to_owned()),
                    fit::MENU_ROW,
                )
            })
            .render_all(cx.has_active_drag())
            .render(|index, _| {
                let id = &ids[index];
                menu_row(
                    ctx,
                    panel,
                    tree,
                    id,
                    child_open.as_ref() == Some(id),
                    into.as_ref() == Some(id),
                    line_row == Some(index),
                    RowMotion {
                        offset: slid.get(index).copied().unwrap_or(0.0),
                        hidden: dragged_at == Some(index),
                        line_top: if line_slot.is_some() && cx.has_active_drag() {
                            -fit::MENU_ROW / 2.0
                        } else {
                            0.0
                        },
                    },
                    window_handle,
                )
                .unwrap_or_else(|| div().flex_none().h(px(fit::MENU_ROW)).into_any_element())
            });
        let empty = ids.is_empty().then(|| {
            div()
                .h(px(fit::MENU_ROW))
                .mx(px(fit::ROW_INSET))
                .px(px(fit::ROW_PADDING))
                .flex()
                .items_center()
                .text_size(px(crate::primitives::tokens::type_size::body()))
                .text_color(p.text_tertiary)
                .child(crate::i18n::t("Empty"))
        });
        let footer = has_links.then(|| {
            let makes = super::groups::makes_group(tree, &panel.parent);
            let mut items = Vec::new();
            for (id, glyph, title, mode) in [
                (
                    "folder-open-all",
                    "plus.app",
                    "Open All in New Tabs".to_owned(),
                    OpenAll::Tabs,
                ),
                (
                    "folder-open-window",
                    "macwindow.badge.plus",
                    "Open All in New Window".to_owned(),
                    OpenAll::Window,
                ),
                (
                    "folder-open-incognito",
                    "eyeglasses",
                    "Open All in Incognito Window".to_owned(),
                    OpenAll::Incognito,
                ),
            ] {
                let opener = ctx.clone();
                let folder = panel.parent.clone();
                items.push(action_row(ctx, id, glyph, title, false, move |cx| {
                    let urls: Vec<String> = opener
                        .tree()
                        .map(|tree| {
                            edits::folder_links(&tree, folder.as_str())
                                .into_iter()
                                .map(|(url, _)| url)
                                .collect()
                        })
                        .unwrap_or_default();
                    opener.open_links(urls, mode, FOLDER_MANY, cx)
                }));
            }
            let grouper = ctx.clone();
            let folder = panel.parent.clone();
            items.push(action_row(
                ctx,
                "folder-add-group",
                "sidebar.left",
                "Add to Sidebar as Group".to_owned(),
                !makes,
                move |_| {
                    super::add_folder_to_sidebar(
                        &grouper.host,
                        &folder,
                        &grouper.window,
                        &grouper.profile,
                    )
                },
            ));
            div()
                .pb(px(fit::ROW_INSET))
                .child(crate::primitives::controls::separator(&p))
                .children(items)
        });
        let closer = ctx.clone();
        let mover = ctx.clone();
        let dropper = ctx.clone();
        let tracked = panel.clone();
        let tracked_ids = ids.clone();
        let link_mover = ctx.clone();
        let link_dropper = ctx.clone();
        let link_tracked = panel.clone();
        let link_ids = ids.clone();
        let probe = CoverProbe::default();
        let link_probe = probe.clone();
        let marker = probe.marker();
        if !*fading && (line_slot.is_some() || into.as_ref().is_some_and(|id| ids.contains(id))) {
            let watcher = ctx.clone();
            let watched_probe = probe.clone();
            let watched_spot = spot.clone();
            let level = panel.level + 1;
            window.on_next_frame(move |window, cx| {
                if watcher.ui.read(cx).spot != watched_spot {
                    return;
                }
                let dragging = cx.has_active_drag();
                if !dragging || !watched_probe.uncovered_at(window.mouse_position(), window) {
                    if dragging {
                        ardia_telemetry::counts::count("bookmark_menu_covered_drop_markers");
                    }
                    let dragged = watcher.ui.read(cx).dragging.clone();
                    super::set_spot(&watcher, None, dragged, level, cx);
                }
            });
        }
        let menu_key = format!("menu:{}", panel.level);
        let selector = format!("bookmark-folder-menu:{}", panel.level);
        let tail_line = line_slot.is_some() && line_row.is_none() && !ids.is_empty();
        out.push(
            deferred(
                anchored()
                    .position(point(
                        px(x - (1.0 - menu_scale(progress)) * fit::MENU_WIDTH / 2.0),
                        px(y - 4.0 * (1.0 - progress)
                            - (1.0 - menu_scale(progress)) * height.unwrap_or(0.0) / 2.0),
                    ))
                    .child(
                        crate::primitives::controls::popover(
                            SharedString::from(format!("bookmark-folder-menu-{}", panel.level)),
                            p.glass,
                            fit::MENU_WIDTH,
                            &p,
                        )
                        .debug_selector(move || selector)
                        .py(px(0.))
                        .opacity(progress)
                        .scale(menu_scale(progress))
                        .when(!p.glass, |this| this.children(menu_material(&p)))
                        .when(!*fading, |this| {
                            let panel_hover = ctx.clone();
                            let panel_level = panel.level;
                            this.child(measure(&ctx.ui, menu_key)).on_hover(
                                move |hovered, _, cx| {
                                    if *hovered {
                                        panel_hover.ui.update(cx, |ui, _| {
                                            enter_panel_hover(ui, panel_level);
                                        });
                                    }
                                },
                            )
                        })
                        .on_mouse_down_out(move |event, _, cx| {
                            if inside_any_panel(&closer, cx, event.position) {
                                return;
                            }
                            closer.ui.update(cx, |ui, cx| {
                                ui.close_all(true);
                                cx.notify();
                            });
                        })
                        .on_drag_move::<BarDrag>(move |event, window, cx| {
                            let inside = event.bounds.contains(&event.event.position)
                                && probe.uncovered_at(event.event.position, window);
                            let dragged = event.drag(cx).id.clone();
                            track_panel(
                                &mover,
                                &tracked,
                                &tracked_ids,
                                inside,
                                event.event.position,
                                Some(&dragged),
                                cx,
                            );
                        })
                        .on_drag_move::<gpui::ExternalItems>(move |event, window, cx| {
                            let inside = event.bounds.contains(&event.event.position)
                                && link_probe.uncovered_at(event.event.position, window);
                            track_panel(
                                &link_mover,
                                &link_tracked,
                                &link_ids,
                                inside,
                                event.event.position,
                                None,
                                cx,
                            );
                        })
                        .on_drop::<BarDrag>(move |drag, _, cx| {
                            super::drop_bookmark(&dropper, &drag.id, cx)
                        })
                        .on_drop::<gpui::ExternalItems>(move |items, _, cx| {
                            super::drop_links(&link_dropper, items, cx)
                        })
                        .child(
                            div()
                                .id(SharedString::from(format!(
                                    "bookmark-folder-scroll-{}",
                                    panel.level
                                )))
                                .max_h(px((max_height - footer_room).max(fit::MENU_ROW * 3.0)))
                                .overflow_y_scroll()
                                .track_scroll(&scroll)
                                .py(px(fit::ROW_INSET))
                                .child(rows)
                                .children(empty)
                                .when(tail_line, |this| {
                                    this.child(
                                        div().relative().h(px(0.)).child(
                                            div()
                                                .absolute()
                                                .left(px(fit::ROW_INSET + fit::ROW_PADDING))
                                                .right(px(fit::ROW_INSET + fit::ROW_PADDING))
                                                .top(px(fit::MENU_ROW / 2.0 - fit::DROP_LINE / 2.0))
                                                .h(px(fit::DROP_LINE))
                                                .rounded(px(1.))
                                                .bg(p.accent),
                                        ),
                                    )
                                }),
                        )
                        .children(footer)
                        .child(marker),
                    ),
            )
            .with_priority(4 + panel.level)
            .into_any_element(),
        );
    }
    ctx.ui.update(cx, |ui, _| {
        ui.menu_lists.retain(|key, _| {
            shown.iter().any(|(panel, _)| {
                format!(
                    "bookmark-folder:{}:{}",
                    ctx.window,
                    super::appear_key(panel)
                ) == *key
            })
        });
    });
    if animating {
        window.request_animation_frame();
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bookmark_folder_submenu_aim_corridor_bounds_remaining_hold_and_releases() {
        let now = std::time::Instant::now();
        let child = gpui::Bounds {
            origin: point(px(220.0), px(40.0)),
            size: gpui::size(px(220.0), px(180.0)),
        };
        let exit = point(px(160.0), px(64.0));
        let hold = Some((0, exit, now));
        assert_eq!(
            submenu_aim_remaining(
                hold,
                0,
                Some(child),
                point(px(185.0), px(92.0)),
                now + Duration::from_millis(160),
            ),
            Some(Duration::from_millis(140)),
        );
        assert_eq!(
            submenu_aim_remaining(
                hold,
                0,
                Some(child),
                point(px(160.0), px(120.0)),
                now + Duration::from_millis(160),
            ),
            None,
        );
        assert_eq!(
            submenu_aim_remaining(
                hold,
                0,
                Some(child),
                point(px(185.0), px(92.0)),
                now + SUBMENU_AIM_HOLD,
            ),
            None,
        );
    }

    #[test]
    fn open_child_bounds_ignores_stale_bounds_for_closed_submenu() {
        let mut ui = super::super::BarUi::new();
        let stale = gpui::Bounds {
            origin: point(px(220.0), px(40.0)),
            size: gpui::size(px(220.0), px(180.0)),
        };
        ui.bounds.insert("menu:1".to_owned(), stale);
        assert_eq!(open_child_bounds(&ui, 0), None);
        ui.panels.push(Panel {
            key: "folder:0".to_owned(),
            parent: BookmarkId::from("folder"),
            from: 0,
            anchor: fit::Rect {
                x: 0.0,
                y: 0.0,
                w: 100.0,
                h: 28.0,
            },
            level: 1,
        });
        assert_eq!(open_child_bounds(&ui, 0), Some(stale));
    }

    #[test]
    fn entering_child_panel_preserves_child_row_hover_and_cancels_parent_hold() {
        let now = std::time::Instant::now();
        let mut ui = super::super::BarUi::new();
        ui.hover_generation = 7;
        ui.aim_hold = Some((0, point(px(160.0), px(64.0)), now));
        ui.hovered_row = Some(row_key(1, &BookmarkId::from("nested")));
        enter_panel_hover(&mut ui, 1);
        assert_eq!(ui.aim_hold, None);
        assert_eq!(ui.hover_generation, 7);

        ui.aim_hold = Some((0, point(px(160.0), px(64.0)), now));
        ui.aim_from = Some((0, point(px(160.0), px(64.0))));
        ui.hovered_row = Some(row_key(0, &BookmarkId::from("parent-row")));
        enter_panel_hover(&mut ui, 1);
        assert_eq!(ui.aim_hold, None);
        assert_eq!(ui.aim_from, None);
        assert_eq!(ui.hover_generation, 8);
    }

    #[test]
    fn expired_or_released_aim_hold_does_not_rearm_without_reentering_open_folder() {
        let now = std::time::Instant::now();
        let mut ui = super::super::BarUi::new();
        let open_folder = BookmarkId::from("open-folder");
        let row_b = BookmarkId::from("row-b");
        let row_c = BookmarkId::from("row-c");
        let row_d = BookmarkId::from("row-d");
        ui.panels.push(Panel {
            key: "open-folder:0".to_owned(),
            parent: open_folder.clone(),
            from: 0,
            anchor: fit::Rect {
                x: 0.0,
                y: 0.0,
                w: 100.0,
                h: 28.0,
            },
            level: 1,
        });
        ui.bounds.insert(
            "menu:1".to_owned(),
            gpui::Bounds {
                origin: point(px(220.0), px(40.0)),
                size: gpui::size(px(220.0), px(180.0)),
            },
        );
        let exit = point(px(160.0), px(64.0));
        let in_corridor = point(px(185.0), px(92.0));
        assert_eq!(
            plan_hover_delay(&mut ui, 0, &open_folder, exit, now),
            Duration::from_millis(fit::HOVER_OPEN_MS),
        );
        assert_eq!(
            plan_hover_delay(&mut ui, 0, &row_b, in_corridor, now),
            SUBMENU_AIM_HOLD,
        );
        assert_eq!(ui.aim_from, None);
        assert!(
            !should_release_aim_hold(&mut ui, 0, in_corridor, now + SUBMENU_AIM_HOLD),
            "expired hold must not cancel the already-due callback on mouse move"
        );
        assert_eq!(
            plan_hover_delay(
                &mut ui,
                0,
                &row_c,
                in_corridor,
                now + SUBMENU_AIM_HOLD + Duration::from_millis(10),
            ),
            Duration::from_millis(fit::HOVER_OPEN_MS),
        );
        assert_eq!(
            plan_hover_delay(
                &mut ui,
                0,
                &row_d,
                in_corridor,
                now + SUBMENU_AIM_HOLD + Duration::from_millis(50),
            ),
            Duration::from_millis(fit::HOVER_OPEN_MS),
        );
        assert_eq!(
            plan_hover_delay(
                &mut ui,
                0,
                &open_folder,
                exit,
                now + SUBMENU_AIM_HOLD + Duration::from_millis(80),
            ),
            Duration::from_millis(fit::HOVER_OPEN_MS),
        );
        assert_eq!(
            plan_hover_delay(
                &mut ui,
                0,
                &row_b,
                in_corridor,
                now + SUBMENU_AIM_HOLD + Duration::from_millis(90),
            ),
            SUBMENU_AIM_HOLD,
        );
    }
}
