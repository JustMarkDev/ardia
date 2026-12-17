use super::*;

pub const FOLDER_RING_OUTSET: f32 = 3.0;
pub const FOLDER_RING_WIDTH: f32 = 2.0;
pub const FOLDER_RING_FROM_SCALE: f32 = 0.92;

thread_local! {
    static RINGS: std::cell::RefCell<std::collections::HashMap<(String, TabId), drag_motion::Slide>> =
        std::cell::RefCell::new(std::collections::HashMap::new());
}

pub fn folder_rings(
    window: &str,
    heads: &[TabId],
    target: Option<&TabId>,
    now: std::time::Instant,
) -> (Vec<(TabId, f32)>, bool) {
    RINGS.with(|cell| {
        let mut rings = cell.borrow_mut();
        if let Some(target) = target {
            rings
                .entry((window.to_owned(), target.clone()))
                .or_insert_with(|| drag_motion::Slide::resting(0.0, drag_motion::ROOM_OMEGA));
        }
        let mut shown = Vec::new();
        let mut moving = false;
        rings.retain(|(win, head), slide| {
            if win != window {
                return true;
            }
            let on = target == Some(head) && heads.contains(head);
            slide.aim(if on { 1.0 } else { 0.0 }, now);
            let value = slide.value(now);
            let still = slide.moving(now);
            moving |= still;
            if value > 0.0 || still {
                shown.push((head.clone(), value));
            }
            on || still || value > 0.0
        });
        (shown, moving)
    })
}

pub(super) fn folder_drop_ring(c: &Chrome, head: &TabId, shown: f32) -> AnyElement {
    let tokens = row_look::tokens_of(c);
    div()
        .id(row_id("folder-drop-ring", head.as_str()))
        .debug_selector(|| "folder-drop-ring".into())
        .absolute()
        .left(px(-FOLDER_RING_OUTSET))
        .top(px(-FOLDER_RING_OUTSET))
        .right(px(-FOLDER_RING_OUTSET))
        .bottom(px(-FOLDER_RING_OUTSET))
        .rounded(px(
            ardia_theme::tokens::radius::pinned() + FOLDER_RING_OUTSET
        ))
        .continuous_corners()
        .border(px(FOLDER_RING_WIDTH))
        .border_color(tokens.drop_mark)
        .bg(tokens.folder_drop_fill)
        .opacity(shown)
        .scale(FOLDER_RING_FROM_SCALE + (1.0 - FOLDER_RING_FROM_SCALE) * shown)
        .into_any_element()
}
