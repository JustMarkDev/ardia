use gpui::{AnyElement, prelude::*};

use crate::msg::Msg;
use crate::primitives::icons::Icon;
use crate::window::chrome::Chrome;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct EmptyFieldButtons {
    pub bookmarks: bool,
    pub extensions: bool,
}

pub fn empty_field_buttons(
    platform: ardia_state::shortcuts::Platform,
    show_bookmarks: bool,
) -> EmptyFieldButtons {
    let no_menu_bar = super::app_menu::shown_on(platform);
    EmptyFieldButtons {
        bookmarks: no_menu_bar && show_bookmarks,
        extensions: no_menu_bar,
    }
}

pub(super) fn empty_field_bookmarks(c: &Chrome) -> AnyElement {
    let emit = c.emit.clone();
    super::field_control_button(
        c,
        "field-bookmarks",
        Icon::Bookmark,
        false,
        crate::content::find_bar::with_shortcut(
            "Bookmarks",
            crate::keybindings::hint(c.state, "manageBookmarks"),
        ),
    )
    .on_click(move |_, window, cx| {
        ardia_telemetry::counts::count("empty_tab_sidebar_bookmarks_opens");
        emit.send(Msg::command("manageBookmarks"), window, cx);
    })
    .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_empty_field_offers_bookmarks_and_extensions_where_no_menu_bar_has_them() {
        use ardia_state::shortcuts::Platform;
        assert_eq!(
            empty_field_buttons(Platform::Mac, true),
            EmptyFieldButtons::default()
        );
        for platform in [Platform::Linux, Platform::Windows] {
            assert_eq!(
                empty_field_buttons(platform, true),
                EmptyFieldButtons {
                    bookmarks: true,
                    extensions: true,
                }
            );
            assert_eq!(
                empty_field_buttons(platform, false),
                EmptyFieldButtons {
                    bookmarks: false,
                    extensions: true,
                }
            );
        }
    }
}
