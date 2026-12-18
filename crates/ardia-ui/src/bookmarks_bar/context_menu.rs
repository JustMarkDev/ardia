use std::rc::Rc;

use ardia_state::BookmarkId;
use gpui::{AnyElement, AnyWindowHandle, App, Pixels, Point, Window};

use super::{BarCtx, escape, popup, run_bar_choice, show_native};
use crate::host::NativeMenuItem;

pub(super) struct BarMenu {
    at: Point<Pixels>,
    node: Option<BookmarkId>,
    items: Vec<NativeMenuItem>,
    open_in: bool,
}

pub(super) fn show(
    ctx: &BarCtx,
    node: Option<BookmarkId>,
    items: Vec<NativeMenuItem>,
    at: Point<Pixels>,
    window_handle: AnyWindowHandle,
    cx: &mut App,
) {
    let run_ctx = ctx.clone();
    let target = node.clone();
    if show_native(&ctx.host, items.clone(), cx, move |choice, cx| {
        let _ = window_handle.update(cx, |_, window, cx| {
            run_bar_choice(&run_ctx, target, &choice, window, cx)
        });
    }) {
        return;
    }
    ctx.ui.update(cx, |ui, cx| {
        ui.close_all(false);
        ui.context_menu = Some(BarMenu {
            at,
            node,
            items,
            open_in: false,
        });
        cx.notify();
    });
}

pub(super) fn render(ctx: &BarCtx, window: &Window, cx: &App) -> Option<AnyElement> {
    let menu = ctx.ui.read(cx).context_menu.as_ref()?;
    let node = menu.node.clone();
    let chooser = ctx.clone();
    let closer = ctx.window.clone();
    let toggler = ctx.ui.clone();
    Some(popup::render(
        "bookmarks-bar-menu",
        &menu.items,
        menu.at,
        ctx.glass,
        &ctx.p,
        window.modifiers().alt,
        menu.open_in,
        Rc::new(move |choice, window, cx| {
            escape(&chooser.window, cx);
            run_bar_choice(&chooser, node.clone(), &choice, window, cx);
        }),
        Rc::new(move |cx| {
            escape(&closer, cx);
        }),
        Rc::new(move |cx| {
            toggler.update(cx, |ui, cx| {
                if let Some(menu) = ui.context_menu.as_mut() {
                    menu.open_in = !menu.open_in;
                    cx.notify();
                }
            })
        }),
    ))
}
