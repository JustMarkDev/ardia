#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FrameActivity {
    ProfileSwipe,
    TabDrag,
    Scroll,
    Animation,
    Keyboard,
    Click,
    Pointer,
    Gesture,
    Drag,
    Redraw,
}

impl FrameActivity {
    pub(super) const ALL: [Self; 10] = [
        Self::ProfileSwipe,
        Self::TabDrag,
        Self::Scroll,
        Self::Animation,
        Self::Keyboard,
        Self::Click,
        Self::Pointer,
        Self::Gesture,
        Self::Drag,
        Self::Redraw,
    ];

    pub fn from_input(kind: &str) -> Option<Self> {
        Some(match kind {
            "key_down" | "key_up" | "modifiers_changed" => Self::Keyboard,
            "mouse_down" | "mouse_up" | "mouse_pressure" | "long_press" => Self::Click,
            "mouse_move" | "mouse_exited" => Self::Pointer,
            "scroll" => Self::Scroll,
            "pinch" | "back_gesture" | "touch" => Self::Gesture,
            "drag" | "touch_drag" | "file_drop" => Self::Drag,
            _ => return None,
        })
    }

    pub(super) fn name(self) -> &'static str {
        match self {
            Self::ProfileSwipe => "profile_swipe",
            Self::TabDrag => "tab_drag",
            Self::Scroll => "scroll",
            Self::Animation => "animation",
            Self::Keyboard => "keyboard",
            Self::Click => "click",
            Self::Pointer => "pointer",
            Self::Gesture => "gesture",
            Self::Drag => "drag",
            Self::Redraw => "redraw",
        }
    }
}
