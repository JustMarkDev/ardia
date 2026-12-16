use gpui::SharedString;

use crate::little_ardia::small_chrome::SmallButton;
use crate::msg::Msg;
use crate::primitives::icons::Icon;

pub const KEEP_ON_TOP_COMMAND: &str = "toggleKeepOnTop";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum KeepOnTopButton {
    #[default]
    Hidden,
    Pinned,
    Unpinned,
}

impl KeepOnTopButton {
    pub const fn shown(offered: bool, kept_on_top: bool) -> Self {
        match (offered, kept_on_top) {
            (false, _) => KeepOnTopButton::Hidden,
            (true, true) => KeepOnTopButton::Pinned,
            (true, false) => KeepOnTopButton::Unpinned,
        }
    }
}

pub fn keep_on_top_button(kept_on_top: bool) -> SmallButton {
    SmallButton {
        id: "little-keep-on-top".into(),
        glyph: if kept_on_top {
            Icon::PinFill
        } else {
            Icon::Pin
        },
        tooltip: if kept_on_top {
            "Stop Keeping Window on Top".into()
        } else {
            "Keep Window on Top".into()
        },
        disabled: false,
        msg: Msg::Command(SharedString::new_static(KEEP_ON_TOP_COMMAND)),
    }
}
