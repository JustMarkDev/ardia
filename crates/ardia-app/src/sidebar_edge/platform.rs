use ardia_ui::sidebar::edge_peek::SidebarEdgeWatch;

pub fn watch(
    _window: &gpui::Window,
    _window_id: ardia_state::WindowId,
    _watch: Option<(
        SidebarEdgeWatch,
        ardia_ui::sidebar::edge_peek::SidebarEdgeSink,
    )>,
    _background: bool,
) {
}
