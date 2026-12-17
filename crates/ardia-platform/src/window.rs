use std::fmt;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct HostWindowHandle(usize);

impl HostWindowHandle {
    pub const NONE: Self = Self(0);

    pub const fn from_raw(raw: usize) -> Self {
        Self(raw)
    }

    pub const fn new(raw: usize) -> Option<Self> {
        if raw == 0 { None } else { Some(Self(raw)) }
    }

    pub fn from_ptr<T>(ptr: *const T) -> Option<Self> {
        Self::new(ptr as usize)
    }

    pub const fn raw(self) -> usize {
        self.0
    }

    pub const fn is_valid(self) -> bool {
        self.0 != 0
    }

    pub const fn as_ptr<T>(self) -> *mut T {
        self.0 as *mut T
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct LogicalRect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

impl LogicalRect {
    pub const fn new(x: f64, y: f64, width: f64, height: f64) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }

    pub const fn from_array(frame: [f64; 4]) -> Self {
        Self {
            x: frame[0],
            y: frame[1],
            width: frame[2],
            height: frame[3],
        }
    }

    pub const fn to_array(self) -> [f64; 4] {
        [self.x, self.y, self.width, self.height]
    }

    pub fn is_usable(self, max_coordinate: f64) -> bool {
        self.to_array()
            .iter()
            .all(|v| v.is_finite() && v.abs() <= max_coordinate)
            && self.width > 0.0
            && self.height > 0.0
    }

    pub fn overlap_area(self, other: Self) -> f64 {
        let left = self.x.max(other.x);
        let right = (self.x + self.width).min(other.x + other.width);
        let bottom = self.y.max(other.y);
        let top = (self.y + self.height).min(other.y + other.height);
        if right <= left || top <= bottom {
            0.0
        } else {
            (right - left) * (top - bottom)
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u16)]
pub enum WindowStateFlag {
    Zoomed = 1 << 0,
    FullScreen = 1 << 1,
    PageFullScreen = 1 << 2,
    Miniaturized = 1 << 3,
    Visible = 1 << 4,
    Key = 1 << 5,
    Occluded = 1 << 6,
    ShownOnScreen = 1 << 7,
    Tiled = 1 << 8,
    KeptOnTop = 1 << 9,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct WindowStateFlags {
    bits: u16,
}

impl WindowStateFlags {
    pub const EMPTY: Self = Self { bits: 0 };

    pub const fn contains(self, flag: WindowStateFlag) -> bool {
        self.bits & (flag as u16) != 0
    }

    pub const fn with(self, flag: WindowStateFlag, enabled: bool) -> Self {
        let mask = flag as u16;
        let bits = if enabled {
            self.bits | mask
        } else {
            self.bits & !mask
        };
        Self { bits }
    }

    pub const fn is_zoomed(self) -> bool {
        self.contains(WindowStateFlag::Zoomed)
    }

    pub const fn is_full_screen(self) -> bool {
        self.contains(WindowStateFlag::FullScreen)
    }

    pub const fn is_page_full_screen(self) -> bool {
        self.contains(WindowStateFlag::PageFullScreen)
    }

    pub const fn is_miniaturized(self) -> bool {
        self.contains(WindowStateFlag::Miniaturized)
    }

    pub const fn is_visible(self) -> bool {
        self.contains(WindowStateFlag::Visible)
    }

    pub const fn is_key(self) -> bool {
        self.contains(WindowStateFlag::Key)
    }

    pub const fn is_occluded(self) -> bool {
        self.contains(WindowStateFlag::Occluded)
    }

    pub const fn is_shown_on_screen(self) -> bool {
        self.contains(WindowStateFlag::ShownOnScreen)
    }

    pub const fn is_tiled(self) -> bool {
        self.contains(WindowStateFlag::Tiled)
    }

    pub const fn is_kept_on_top(self) -> bool {
        self.contains(WindowStateFlag::KeptOnTop)
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct WindowGeometry {
    pub frame: LogicalRect,
    pub flags: WindowStateFlags,
    pub display: Option<String>,
}

impl WindowGeometry {
    pub const fn is_zoomed(&self) -> bool {
        self.flags.is_zoomed()
    }

    pub const fn is_full_screen(&self) -> bool {
        self.flags.is_full_screen()
    }

    pub const fn is_page_full_screen(&self) -> bool {
        self.flags.is_page_full_screen()
    }

    pub const fn is_miniaturized(&self) -> bool {
        self.flags.is_miniaturized()
    }

    pub const fn is_visible(&self) -> bool {
        self.flags.is_visible()
    }

    pub const fn is_visible_on_screen(&self) -> bool {
        self.flags.is_visible() && !self.flags.is_miniaturized()
    }

    pub const fn is_key(&self) -> bool {
        self.flags.is_key()
    }

    pub const fn is_occluded(&self) -> bool {
        self.flags.is_occluded()
    }

    pub const fn is_shown_on_screen(&self) -> bool {
        self.flags.is_shown_on_screen()
    }

    pub const fn is_tiled(&self) -> bool {
        self.flags.is_tiled()
    }

    pub const fn is_kept_on_top(&self) -> bool {
        self.flags.is_kept_on_top()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FrameOpError {
    NotOnScreen,
    FullScreen,
    HasParent,
    InvalidFrame,
    Offscreen,
    Unsupported,
}

impl FrameOpError {
    pub const fn code(self) -> &'static str {
        match self {
            Self::NotOnScreen => "not_on_screen",
            Self::FullScreen => "full_screen",
            Self::HasParent => "has_parent",
            Self::InvalidFrame => "invalid",
            Self::Offscreen => "offscreen",
            Self::Unsupported => "unsupported",
        }
    }
}

impl fmt::Display for FrameOpError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let message = match self {
            Self::NotOnScreen => "window is not on screen",
            Self::FullScreen => "window is full screen",
            Self::HasParent => "window is attached to a parent window",
            Self::InvalidFrame => "frame must be finite with positive width and height",
            Self::Offscreen => "frame does not overlap any display",
            Self::Unsupported => "operation is not supported on this platform",
        };
        f.write_str(message)
    }
}

impl std::error::Error for FrameOpError {}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum WindowRole {
    Dialog,
    Floating,
}

impl WindowRole {
    pub const fn subrole(self) -> &'static str {
        match self {
            Self::Dialog => "AXDialog",
            Self::Floating => "AXFloatingWindow",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct CallerApp {
    pub id: String,
    pub pid: Option<i32>,
}

impl CallerApp {
    pub fn new(id: impl Into<String>, pid: Option<i32>) -> Self {
        Self { id: id.into(), pid }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        CallerApp, FrameOpError, HostWindowHandle, LogicalRect, WindowGeometry, WindowRole,
        WindowStateFlag, WindowStateFlags,
    };

    #[test]
    fn host_window_handle_tracks_validity_and_pointer_roundtrips() {
        assert!(!HostWindowHandle::NONE.is_valid());
        assert_eq!(HostWindowHandle::new(0), None);
        let value = 42u8;
        let ptr = &raw const value;
        let handle = HostWindowHandle::from_ptr(ptr).expect("non-null pointer");
        assert!(handle.is_valid());
        assert_eq!(handle.raw(), ptr as usize);
        assert_eq!(handle.as_ptr::<u8>(), ptr.cast_mut());
    }

    #[test]
    fn logical_rect_validates_bounds_and_computes_overlap() {
        let rect = LogicalRect::from_array([10.0, 20.0, 800.0, 600.0]);
        assert_eq!(rect.to_array(), [10.0, 20.0, 800.0, 600.0]);
        assert!(rect.is_usable(100_000.0));
        assert!(!LogicalRect::new(0.0, 0.0, 0.0, 600.0).is_usable(100_000.0));
        assert!(!LogicalRect::new(f64::NAN, 0.0, 800.0, 600.0).is_usable(100_000.0));
        assert!(!LogicalRect::new(200_000.0, 0.0, 800.0, 600.0).is_usable(100_000.0));

        let screen = LogicalRect::new(0.0, 0.0, 1000.0, 1000.0);
        assert_eq!(rect.overlap_area(screen), 800.0 * 600.0);
        let far = LogicalRect::new(2000.0, 2000.0, 400.0, 400.0);
        assert_eq!(far.overlap_area(screen), 0.0);
    }

    #[test]
    fn window_geometry_flags_track_visibility_and_state() {
        let flags = WindowStateFlags::EMPTY
            .with(WindowStateFlag::Visible, true)
            .with(WindowStateFlag::Zoomed, true)
            .with(WindowStateFlag::Key, true)
            .with(WindowStateFlag::Tiled, true);
        let geometry = WindowGeometry {
            frame: LogicalRect::new(0.0, 0.0, 1280.0, 720.0),
            flags,
            display: Some("main".to_owned()),
        };
        assert!(geometry.is_visible());
        assert!(geometry.is_visible_on_screen());
        assert!(geometry.is_zoomed());
        assert!(geometry.is_key());
        assert!(geometry.is_tiled());
        assert!(!geometry.is_full_screen());
        assert!(!geometry.is_miniaturized());

        let miniaturized = WindowGeometry {
            flags: flags.with(WindowStateFlag::Miniaturized, true),
            ..geometry
        };
        assert!(miniaturized.is_visible());
        assert!(miniaturized.is_miniaturized());
        assert!(!miniaturized.is_visible_on_screen());
    }

    #[test]
    fn frame_op_error_roles_and_caller_app_expose_stable_values() {
        assert_eq!(FrameOpError::InvalidFrame.code(), "invalid");
        assert_eq!(FrameOpError::Offscreen.code(), "offscreen");
        assert_eq!(FrameOpError::Unsupported.code(), "unsupported");
        assert!(!FrameOpError::NotOnScreen.to_string().is_empty());
        assert_eq!(WindowRole::Dialog.subrole(), "AXDialog");
        assert_eq!(WindowRole::Floating.subrole(), "AXFloatingWindow");
        let caller = CallerApp::new("com.apple.mail", Some(1234));
        assert_eq!(caller.id, "com.apple.mail");
        assert_eq!(caller.pid, Some(1234));
    }
}
