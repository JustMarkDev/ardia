use super::*;

pub(super) fn land_tile(window: &str, tab: &TabId, state: &ActiveDrag) {
    if state.kind != DragKind::Tile || !matches!(state.aim.spot, Some(DropSpot::Tile(_))) {
        return;
    }
    let (Some(pointer), Some(grid), Some(shown)) =
        (state.grip.pointer, state.tiles_now(), state.grip.face)
    else {
        return;
    };
    let key = match state.subject.folder() {
        Some((folder, _)) => crate::sidebar::tab_row::row_key("tile:folder", folder),
        None => crate::sidebar::tab_row::row_key("tile", tab.as_str()),
    };
    let scale = crate::scale::current();
    let face = pointer - state.grip.grab - grid.origin;
    crate::sidebar::pinned_grid::reflow::land(
        window,
        key,
        crate::sidebar::pinned_grid::reflow::Place {
            x: f32::from(face.x) / scale + shown.shift_x,
            y: f32::from(face.y) / scale + shown.shift_y,
            w: shown.w,
        },
    );
}
