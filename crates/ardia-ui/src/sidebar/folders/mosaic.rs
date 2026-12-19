use super::*;

pub(in crate::sidebar) fn mosaic_cell(height: f32, scale: DeviceScale) -> f32 {
    if !scale.usable() {
        return MOSAIC_CELL.min((height / 2.0 - 1.0).max(0.0));
    }
    let border = scale.drawn_pixels(1.0).max(1.0);
    let room = (scale.drawn_pixels(height) / 2.0).floor() - border;
    MOSAIC_CELL.min(scale.points_of(room.max(0.0)))
}

pub fn folder_mosaic(c: &Chrome, members: &[Arc<Tab>]) -> AnyElement {
    mosaic(members, DeviceScale::of(c), |tab, cell| {
        div()
            .debug_selector({
                let id = tab.id.clone();
                move || format!("folder-mosaic-icon:{}", id.as_str())
            })
            .child(member_icon::member_icon(
                c,
                tab,
                row_look::row_marks(c.state, tab),
                cell,
            ))
    })
}

pub(crate) fn mosaic<T, G: IntoElement>(
    members: &[T],
    scale: DeviceScale,
    glyph: impl Fn(&T, f32) -> G,
) -> AnyElement {
    let cell = mosaic_cell(sidebar::pinned_tile_height(), scale);
    div()
        .size_full()
        .flex()
        .flex_col()
        .justify_around()
        .children(mosaic_rows(members).into_iter().map(|row| {
            div()
                .flex()
                .items_center()
                .justify_around()
                .children(row.iter().map(|member| {
                    div()
                        .flex_none()
                        .size(px(cell))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(glyph(member, cell))
                }))
        }))
        .into_any_element()
}
