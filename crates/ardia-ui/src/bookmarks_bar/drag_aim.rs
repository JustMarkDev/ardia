use ardia_state::BookmarkId;
use ardia_state::bookmarks::BookmarkNode;
use gpui::{App, Pixels, Window};

use super::fit::{self, ItemHit, Spot};
use super::{BarCtx, bar_zone_items, set_spot};
use crate::primitives::cover_probe::CoverProbe;

pub(super) fn track_bar(
    ctx: &BarCtx,
    inside: bool,
    at: gpui::Point<Pixels>,
    dragged: Option<&BookmarkId>,
    cx: &mut App,
) {
    let Some(tree) = ctx.tree() else {
        return;
    };
    let x = crate::scale::points(at.x);
    let under_sidebar = ctx
        .ui
        .read(cx)
        .sidebar_edge
        .holds(x, crate::scale::points(at.y));
    let next = if inside && !under_sidebar {
        let other = ctx.ui.read(cx).rect("other");
        if let Some(other) = other.filter(|o| x >= o.x - 6.0) {
            let _ = other;
            Some(Spot::Into(tree.other()))
        } else {
            let items = bar_zone_items(ctx, &tree, cx);
            match fit::zone_hit(&items, x, dragged, fit::ITEM_GAP) {
                ItemHit::Into(id) => Some(Spot::Into(id)),
                ItemHit::Slot(slot) => Some(Spot::Slot {
                    parent: tree.bar(),
                    slot: slot.min(items.len()),
                }),
            }
        }
    } else {
        let mine = matches!(&ctx.ui.read(cx).spot, Some(Spot::Slot { parent, .. }) if parent == &tree.bar())
            || matches!(&ctx.ui.read(cx).spot, Some(Spot::Into(id)) if tree.get(id.as_str()).and_then(BookmarkNode::parent) == Some(&tree.bar()) || id == &tree.other());
        if !mine {
            return;
        }
        None
    };
    let next = next.filter(|spot| match (spot, dragged) {
        (Spot::Into(target), Some(dragged)) => !fit::is_within(&tree, target, dragged),
        _ => true,
    });
    set_spot(ctx, next, dragged.cloned(), 0, cx);
}

pub(super) fn clear_covered_spot(
    ctx: &BarCtx,
    probe: &CoverProbe,
    aimed: Option<Spot>,
    level: usize,
    window: &Window,
    covered: impl FnOnce() + 'static,
) {
    let (ctx, probe) = (ctx.clone(), probe.clone());
    window.on_next_frame(move |window, cx| {
        if ctx.ui.read(cx).spot != aimed {
            return;
        }
        let dragging = cx.has_active_drag();
        let at = window.mouse_position();
        let left = probe.bounds().is_some_and(|area| !area.contains(&at));
        if dragging && (left || probe.uncovered_at(at, window)) {
            return;
        }
        if dragging {
            covered();
        }
        let dragged = ctx.ui.read(cx).dragging.clone();
        set_spot(&ctx, None, dragged, level, cx);
    });
}
