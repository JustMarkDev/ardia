#[derive(Clone, Copy, Debug)]
pub(super) struct ScreenRect {
    pub(super) x: f64,
    pub(super) y: f64,
    pub(super) width: f64,
    pub(super) height: f64,
}

impl ScreenRect {
    fn top(self) -> f64 {
        self.y + self.height
    }

    fn contains_pointer(self, pointer: ScreenPoint) -> bool {
        pointer.x >= self.x
            && pointer.x < self.x + self.width
            && pointer.y > self.y
            && pointer.y <= self.top()
    }
}

#[derive(Clone, Copy, Debug)]
pub(super) struct ScreenPoint {
    pub(super) x: f64,
    pub(super) y: f64,
}

#[derive(Clone, Copy, Debug)]
pub(super) struct MenuBarSample {
    pub(super) on_active_space: bool,
    pub(super) screen_frame: ScreenRect,
    pub(super) window_frame: ScreenRect,
    pub(super) safe_area_top: f64,
    pub(super) menu_bar_visible: bool,
    pub(super) always_visible_in_full_screen: bool,
    pub(super) screen_has_menu_bar: bool,
    pub(super) pointer: ScreenPoint,
}

pub(super) fn menu_bar_shown_over_window(sample: MenuBarSample) -> bool {
    if !sample.on_active_space {
        return false;
    }
    let screen_top = sample.screen_frame.top();
    let window_top = sample.window_frame.top();
    let spans_screen = sample.window_frame.width >= sample.screen_frame.width - 0.5;
    if spans_screen && window_top < screen_top - sample.safe_area_top - 0.5 {
        return true;
    }
    if !sample.screen_has_menu_bar || !sample.menu_bar_visible {
        return false;
    }
    if sample.safe_area_top > 0.0 && sample.always_visible_in_full_screen {
        return true;
    }
    sample.screen_frame.contains_pointer(sample.pointer)
}

#[cfg(test)]
mod tests {
    use super::{MenuBarSample, ScreenPoint, ScreenRect, menu_bar_shown_over_window};

    const MACBOOK_SCREEN: ScreenRect = ScreenRect {
        x: 0.0,
        y: 0.0,
        width: 1512.0,
        height: 982.0,
    };

    const MACBOOK_NOTCH_TOP: f64 = 32.0;

    const MACBOOK_FULL_WINDOW: ScreenRect = ScreenRect {
        x: 0.0,
        y: 0.0,
        width: 1512.0,
        height: 950.0,
    };

    const EXTERNAL_SCREEN: ScreenRect = ScreenRect {
        x: 1512.0,
        y: 0.0,
        width: 1920.0,
        height: 1080.0,
    };

    const EXTERNAL_FULL_WINDOW: ScreenRect = ScreenRect {
        x: 1512.0,
        y: 0.0,
        width: 1920.0,
        height: 1080.0,
    };

    fn macbook_sample(pointer: ScreenPoint) -> MenuBarSample {
        MenuBarSample {
            on_active_space: true,
            screen_frame: MACBOOK_SCREEN,
            window_frame: MACBOOK_FULL_WINDOW,
            safe_area_top: MACBOOK_NOTCH_TOP,
            menu_bar_visible: true,
            always_visible_in_full_screen: false,
            screen_has_menu_bar: true,
            pointer,
        }
    }

    fn external_sample(pointer: ScreenPoint) -> MenuBarSample {
        MenuBarSample {
            on_active_space: true,
            screen_frame: EXTERNAL_SCREEN,
            window_frame: EXTERNAL_FULL_WINDOW,
            safe_area_top: 0.0,
            menu_bar_visible: true,
            always_visible_in_full_screen: false,
            screen_has_menu_bar: true,
            pointer,
        }
    }

    #[test]
    fn external_display_reveal_does_not_restore_notched_macbook_frame() {
        let on_external = ScreenPoint {
            x: 2100.0,
            y: 1078.0,
        };
        assert!(menu_bar_shown_over_window(external_sample(on_external)));
        assert!(!menu_bar_shown_over_window(macbook_sample(on_external)));
    }

    #[test]
    fn notched_macbook_reveal_does_not_restore_external_display_frame() {
        let on_macbook = ScreenPoint { x: 640.0, y: 982.0 };
        assert!(menu_bar_shown_over_window(macbook_sample(on_macbook)));
        assert!(!menu_bar_shown_over_window(external_sample(on_macbook)));
    }

    #[test]
    fn vertically_stacked_displays_do_not_share_seam_reveal() {
        let upper_external = ScreenRect {
            x: 0.0,
            y: 982.0,
            width: 1920.0,
            height: 1080.0,
        };
        let seam_pointer = ScreenPoint { x: 640.0, y: 982.0 };
        let upper = MenuBarSample {
            screen_frame: upper_external,
            window_frame: upper_external,
            ..external_sample(seam_pointer)
        };
        assert!(menu_bar_shown_over_window(macbook_sample(seam_pointer)));
        assert!(!menu_bar_shown_over_window(upper));
    }

    #[test]
    fn never_hide_keeps_frame_on_notched_and_external_displays_regardless_of_pointer() {
        let on_external = ScreenPoint {
            x: 2100.0,
            y: 500.0,
        };
        let macbook = MenuBarSample {
            always_visible_in_full_screen: true,
            ..macbook_sample(on_external)
        };
        let external = MenuBarSample {
            window_frame: ScreenRect {
                height: 1055.0,
                ..EXTERNAL_FULL_WINDOW
            },
            always_visible_in_full_screen: true,
            ..external_sample(on_external)
        };
        assert!(menu_bar_shown_over_window(macbook));
        assert!(menu_bar_shown_over_window(external));
    }

    #[test]
    fn secondary_notched_display_without_separate_spaces_has_no_menu_bar() {
        let sample = MenuBarSample {
            screen_has_menu_bar: false,
            always_visible_in_full_screen: true,
            ..macbook_sample(ScreenPoint { x: 640.0, y: 980.0 })
        };
        assert!(!menu_bar_shown_over_window(sample));
    }

    #[test]
    fn single_display_notched_and_non_notched_follow_visibility_and_geometry() {
        let on_macbook = ScreenPoint { x: 640.0, y: 980.0 };
        assert!(!menu_bar_shown_over_window(MenuBarSample {
            menu_bar_visible: false,
            ..macbook_sample(on_macbook)
        }));
        assert!(menu_bar_shown_over_window(macbook_sample(on_macbook)));
        assert!(!menu_bar_shown_over_window(MenuBarSample {
            on_active_space: false,
            ..macbook_sample(on_macbook)
        }));

        let single_external = ScreenRect {
            x: 0.0,
            y: 0.0,
            width: 1920.0,
            height: 1080.0,
        };
        let on_single_external = ScreenPoint {
            x: 960.0,
            y: 1080.0,
        };
        let base_non_notched = MenuBarSample {
            on_active_space: true,
            screen_frame: single_external,
            window_frame: single_external,
            safe_area_top: 0.0,
            menu_bar_visible: false,
            always_visible_in_full_screen: false,
            screen_has_menu_bar: true,
            pointer: on_single_external,
        };
        assert!(!menu_bar_shown_over_window(base_non_notched));
        assert!(menu_bar_shown_over_window(MenuBarSample {
            menu_bar_visible: true,
            ..base_non_notched
        }));
        assert!(menu_bar_shown_over_window(MenuBarSample {
            window_frame: ScreenRect {
                height: 1055.0,
                ..single_external
            },
            ..base_non_notched
        }));
        assert!(!menu_bar_shown_over_window(MenuBarSample {
            window_frame: ScreenRect {
                x: 100.0,
                y: 80.0,
                width: 1200.0,
                height: 800.0,
            },
            ..base_non_notched
        }));
    }
}
