mod buttons;
mod choice_card;
pub use choice_card::{CHOICE_CARD_GAP, CHOICE_CARD_MARK_GAP, ChoiceCard, ChoiceInk};
mod compact;
pub use compact::CommandOptionLook;
pub(crate) use compact::{action_chip, compact_action, inline_action, media_action};
pub(crate) mod flow_buttons;
mod forms;
mod menu;
mod native_tooltip;
mod navigation;
mod notice;
#[cfg(test)]
mod notice_tests;
mod page_variants;
mod pinned;
pub(crate) use pinned::{PinnedApp, PinnedLayers, PinnedTile};
pub use pinned::{SplitSeat, TileInk};
mod pointed;
mod popup_width;
pub use pointed::*;
mod surfaces;
mod switcher;
mod tabs;
pub(crate) use tabs::TabControl;

use std::rc::Rc;

use gpui::{App, ClickEvent, Window};

pub use buttons::*;
pub use forms::*;
pub use menu::*;
pub use native_tooltip::*;
pub(crate) use navigation::NavigationCapsule;
pub use notice::*;
pub use page_variants::{LinkTone, SWATCH_PRESS_OPACITY, choice_fill};
pub use surfaces::*;

pub type ClickHandler = Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>;
pub type ValueHandler<T> = Rc<dyn Fn(T, &mut Window, &mut App)>;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slider_values_clamp_and_snap_to_steps() {
        assert_eq!(slider_value(50.0, 0.0, 100.0, None), 0.5);
        assert_eq!(slider_value(-20.0, 0.0, 100.0, None), 0.0);
        assert_eq!(slider_value(500.0, 0.0, 100.0, None), 1.0);
        assert_eq!(slider_value(52.0, 0.0, 100.0, Some(12)), 6.0 / 12.0);
        assert_eq!(slider_value(10.0, 0.0, 0.0, Some(12)), 0.0);
        assert_eq!(slider_value(f32::NAN, 0.0, 10.0, None), 0.0);
    }

    #[test]
    fn slider_arrow_keys_step_and_home_end_jump() {
        let key = |name: &str| gpui::Keystroke {
            key: name.into(),
            ..Default::default()
        };
        let nine = Some(9);
        assert_eq!(slider_key(&key("right"), 2.0 / 9.0, nine), Some(3.0 / 9.0));
        assert_eq!(slider_key(&key("up"), 2.0 / 9.0, nine), Some(3.0 / 9.0));
        assert_eq!(slider_key(&key("left"), 2.0 / 9.0, nine), Some(1.0 / 9.0));
        assert_eq!(slider_key(&key("down"), 0.0, nine), Some(0.0));
        assert_eq!(slider_key(&key("right"), 1.0, nine), Some(1.0));
        assert_eq!(slider_key(&key("home"), 0.5, nine), Some(0.0));
        assert_eq!(slider_key(&key("end"), 0.5, nine), Some(1.0));
        assert_eq!(slider_key(&key("right"), 0.5, None), Some(0.6));
        assert_eq!(slider_key(&key("tab"), 0.5, nine), None);
        assert_eq!(slider_key(&key("space"), 0.5, nine), None);
        let shifted = gpui::Keystroke {
            key: "right".into(),
            modifiers: gpui::Modifiers::shift(),
            ..Default::default()
        };
        assert_eq!(slider_key(&shifted, 0.5, nine), None);
        assert_eq!(slider_nudged(4.0 / 9.0, nine, 1), 5.0 / 9.0);
        assert_eq!(slider_nudged(8.0 / 9.0, nine, 3), 1.0);
    }
}
