use super::{
    FIELD_BORDER, FIELD_CONTROL_BOX, FIELD_CONTROL_INSET, FIELD_EMPTY_LEFT, FIELD_INCOGNITO_ICON,
    FIELD_INCOGNITO_MARGIN, FIELD_TEXT_ALONE, FIELD_TEXT_GAP, FieldButtons, field_load_width,
};
use crate::primitives::tokens::{Curve, Tween, duration};
use crate::sidebar::header::{
    DOWNLOADS_GAP, DOWNLOADS_SIZE, HEADER_RIGHT, INDICATOR_ICON_WIDTH, INDICATOR_X,
    indicator_wanted,
};
use crate::window::caption_buttons::{CORNER_INSET, Spot, corner_room, placement, platform};
use crate::window::chrome::Chrome;
use crate::window::layout::ChromeLayout;

fn downloads_room(downloads_in_header: bool) -> f32 {
    if downloads_in_header {
        DOWNLOADS_SIZE + DOWNLOADS_GAP
    } else {
        0.0
    }
}

pub fn indicator_room(sidebar_width: f32, downloads_in_header: bool) -> f32 {
    sidebar_width - INDICATOR_X - HEADER_RIGHT - downloads_room(downloads_in_header)
}

pub fn centred_indicator_room(sidebar_width: f32, downloads_in_header: bool) -> f32 {
    sidebar_width - 2.0 * (HEADER_RIGHT + downloads_room(downloads_in_header))
}

pub fn trailing_width(update_width: f32, downloads_in_header: bool) -> f32 {
    match (update_width > 0.0, downloads_in_header) {
        (true, true) => update_width + crate::sidebar::update_button::GAP + DOWNLOADS_SIZE,
        (true, false) => update_width,
        (false, true) => DOWNLOADS_SIZE,
        (false, false) => 0.0,
    }
}

pub fn centred_leading(update_width: f32, downloads_in_header: bool) -> f32 {
    HEADER_RIGHT + trailing_width(update_width, downloads_in_header)
}

pub fn corner_over_peek(layout: &ChromeLayout) -> Option<[f32; 2]> {
    if !layout.trailing || layout.sidebar.is_some() || layout.peek.is_none() {
        return None;
    }
    let settled = placement(platform(), Spot::DiaSidebar, false, layout.window_frame).corner;
    let [right, y] = layout.caption_corner?;
    let peek = layout.resting_peek();
    let covers_name = right - CORNER_INSET > peek.x + INDICATOR_X;
    let room = peek.right() - right + corner_room(settled.len());
    (covers_name && !settled.is_empty()).then_some([room, y - peek.y])
}

pub fn corner_claim(c: &Chrome) -> f32 {
    let icon = if indicator_wanted(c) {
        INDICATOR_ICON_WIDTH + DOWNLOADS_GAP
    } else {
        0.0
    };
    corner_over_peek(c.layout).map_or(0.0, |[room, _]| room + icon)
}

const FIELD_ADDRESS_MIN: f32 = 26.0;
const FIELD_ADDRESS_PREFERRED: f32 = 82.0;
const FIELD_ADDRESS_SHARE: f32 = 0.48;

pub(super) fn field_accessory_room(
    sidebar_width: f32,
    buttons: Option<FieldButtons>,
    incognito: bool,
    bookmarks: bool,
    requested: f32,
) -> f32 {
    let chrome = match buttons {
        None if incognito => FIELD_TEXT_GAP + FIELD_CONTROL_INSET,
        None => FIELD_EMPTY_LEFT + FIELD_CONTROL_INSET,
        Some(buttons) => {
            let text = if buttons.leading {
                FIELD_CONTROL_INSET + FIELD_TEXT_GAP
            } else if incognito {
                FIELD_TEXT_GAP
            } else {
                FIELD_TEXT_ALONE
            };
            let controls = [buttons.leading, buttons.page, buttons.site_controls]
                .into_iter()
                .filter(|shown| *shown)
                .count();
            FIELD_CONTROL_INSET + text + controls as f32 * FIELD_CONTROL_BOX
        }
    };
    let field_width = field_load_width(sidebar_width);
    let cue = if incognito {
        FIELD_INCOGNITO_MARGIN + FIELD_INCOGNITO_ICON
    } else {
        0.0
    };
    let bookmark = if bookmarks { FIELD_CONTROL_BOX } else { 0.0 };
    let available = field_width - 2.0 * FIELD_BORDER - chrome - cue - bookmark;
    let preferred = (field_width * FIELD_ADDRESS_SHARE).max(FIELD_ADDRESS_PREFERRED);
    let room = (available - preferred).max(0.0);
    if available - requested >= FIELD_ADDRESS_MIN {
        room.max(requested)
    } else {
        room
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DownloadsHome {
    Header,
    Strip,
}

type DownloadsKey = (ardia_state::WindowId, DownloadsHome);

thread_local! {
    static DOWNLOADS_SHOWN: std::cell::RefCell<std::collections::HashMap<DownloadsKey, Tween>> =
        std::cell::RefCell::default();
}

pub fn downloads_presence(
    window: &ardia_state::WindowId,
    home: DownloadsHome,
    shown: bool,
    still: bool,
) -> (f32, bool) {
    let now = crate::sidebar::motion_clock::now();
    let to = if shown { 1.0 } else { 0.0 };
    DOWNLOADS_SHOWN.with_borrow_mut(|all| {
        let tween = all
            .entry((window.clone(), home))
            .or_insert_with(|| Tween::at(to));
        if still {
            tween.jump(to);
        } else {
            let curve = if shown { Curve::Enter } else { Curve::Exit };
            tween.retarget(to, duration::BASE, curve, now);
        }
        (tween.value(now), tween.running(now))
    })
}

#[cfg(test)]
pub fn land_downloads(window: &ardia_state::WindowId) {
    DOWNLOADS_SHOWN.with_borrow_mut(|all| {
        for (_, tween) in all.iter_mut().filter(|((w, _), _)| w == window) {
            tween.jump(tween.to);
        }
    });
}

pub fn forget_downloads(window: &ardia_state::WindowId) {
    DOWNLOADS_SHOWN.with_borrow_mut(|all| all.retain(|(w, _), _| w != window));
}

pub fn header_downloads(
    c: &crate::window::chrome::Chrome,
    here: bool,
    after_update: bool,
) -> [Option<gpui::AnyElement>; 2] {
    use gpui::IntoElement;
    let still = crate::sidebar::motion_clock::still();
    let (shown, showing) = downloads_presence(&c.window.id, DownloadsHome::Header, here, still);
    let lead = if after_update {
        crate::sidebar::update_button::GAP
    } else {
        0.0
    };
    let button = (shown > 0.0).then(|| {
        let button = crate::sidebar::header::downloads_button(
            c,
            crate::popovers::downloads::ButtonSpot::Header,
        );
        downloads_slot(button, shown, lead + DOWNLOADS_SIZE).into_any_element()
    });
    let driver = crate::sidebar::strip_motion::frame_driver(showing).into_any_element();
    [button, Some(driver)]
}

pub fn downloads_slot(button: gpui::AnyElement, shown: f32, room: f32) -> gpui::Div {
    use gpui::{ParentElement, Styled};
    gpui::div()
        .flex_none()
        .w(crate::scale::px(room * shown))
        .h(crate::scale::px(DOWNLOADS_SIZE))
        .overflow_hidden()
        .flex()
        .justify_end()
        .opacity(shown)
        .child(button)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_indicator_room_leaves_space_for_downloads_in_the_header() {
        assert_eq!(indicator_room(240.0, false), 148.0);
        assert_eq!(indicator_room(240.0, true), 114.0);
    }

    #[test]
    fn in_full_screen_the_name_centres_on_the_sidebar_at_every_width() {
        for width in [150.0, 205.0, 240.0, 320.0, 400.0, 480.0] {
            for update_width in [0.0, 24.0, 70.0] {
                for downloads in [false, true] {
                    let left = centred_leading(update_width, downloads);
                    let right = width - HEADER_RIGHT - trailing_width(update_width, downloads);
                    assert_eq!(
                        (left + right) / 2.0,
                        width / 2.0,
                        "width {width}, update {update_width}, downloads {downloads}"
                    );
                }
            }
        }
    }

    #[test]
    fn the_centred_name_keeps_the_header_buttons_room_on_both_sides() {
        assert_eq!(centred_indicator_room(240.0, false), 224.0);
        assert_eq!(centred_indicator_room(240.0, true), 156.0);
        assert_eq!(trailing_width(0.0, true), DOWNLOADS_SIZE);
        assert_eq!(
            trailing_width(24.0, true),
            24.0 + crate::sidebar::update_button::GAP + DOWNLOADS_SIZE
        );
        assert_eq!(trailing_width(0.0, false), 0.0);
    }

    #[test]
    fn sidebar_extensions_borrow_url_space_only_when_the_whole_row_fits() {
        use crate::content::toolbar::{items_width, sidebar_field_items, sidebar_field_row};
        use crate::sidebar::field_buttons;
        let row = sidebar_field_row();
        let always = Some(field_buttons(true, false, false));
        let hover = Some(field_buttons(false, true, false));
        let fit = |width, buttons, count| {
            let room = field_accessory_room(width, buttons, false, false, items_width(&row, count));
            sidebar_field_items(&row, room, false, count, false).count()
        };
        assert_eq!(fit(190.0, hover, 10), 1);
        assert_eq!(fit(250.0, hover, 10), 2);
        assert_eq!(fit(300.0, hover, 10), 3);
        assert_eq!(fit(190.0, None, 10), 2);
        assert_eq!(field_accessory_room(188.0, always, false, false, 0.0), 23.0);
        assert_eq!(
            field_accessory_room(188.0, always, false, false, 50.0),
            50.0
        );
        assert_eq!(field_accessory_room(188.0, always, true, false, 76.0), 0.0);
        for width in ardia_theme::layout::SIDEBAR_MIN_WIDTH as usize
            ..=ardia_theme::layout::SIDEBAR_MAX_WIDTH as usize
        {
            for (buttons, bookmarks, chrome) in [
                (None, false, 17.0),
                (None, true, 41.0),
                (hover, false, 63.0),
                (always, false, 64.0),
            ] {
                let available = field_load_width(width as f32) - 2.0 * FIELD_BORDER - chrome;
                for casting in [false, true] {
                    for pins in 0..=20 {
                        let requested = items_width(&row, pins + usize::from(casting));
                        let room = field_accessory_room(
                            width as f32,
                            buttons,
                            false,
                            bookmarks,
                            requested,
                        );
                        let items = sidebar_field_items(&row, room, casting, pins, bookmarks);
                        assert_eq!(items.cast, casting);
                        assert!(items_width(&row, items.count()) <= available - FIELD_ADDRESS_MIN);
                        if requested <= available - FIELD_ADDRESS_MIN {
                            assert_eq!(items.actions, pins, "{width} pt, {buttons:?}");
                        } else {
                            assert!(items.overflow);
                        }
                    }
                }
            }
        }
    }
}
