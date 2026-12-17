use super::*;

pub fn bookmarks_bar(c: &Chrome, width: f32, window: &Window, cx: &mut App) -> AnyElement {
    let ctx = BarCtx::of(c, cx);
    let edge = SidebarEdge::of(c.layout);
    ctx.ui.update(cx, |ui, _| ui.sidebar_edge = edge);
    div()
        .h(px(fit::drawn_height(c.window.id.as_str())))
        .overflow_hidden()
        .child(BarView {
            tree: c.state.bookmarks_of(&ctx.profile).cloned(),
            import_dismissed: c.state.settings.bookmarks_import_dismissed,
            ink: ink(c),
            top_radius: fit::top_radius(c.layout),
            width,
            window_handle: window.window_handle(),
            ctx,
        })
        .into_any_element()
}
