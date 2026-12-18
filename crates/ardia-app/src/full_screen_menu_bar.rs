#[cfg(any(target_os = "macos", test))]
#[derive(Clone, Copy, Debug)]
struct ScreenRect {
    x: f64,
    y: f64,
    width: f64,
    height: f64,
}

#[cfg(any(target_os = "macos", test))]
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

#[cfg(any(target_os = "macos", test))]
#[derive(Clone, Copy, Debug)]
struct ScreenPoint {
    x: f64,
    y: f64,
}

#[cfg(any(target_os = "macos", test))]
#[derive(Clone, Copy, Debug)]
struct MenuBarSample {
    on_active_space: bool,
    screen_frame: ScreenRect,
    window_frame: ScreenRect,
    safe_area_top: f64,
    menu_bar_visible: bool,
    always_visible_in_full_screen: bool,
    screen_has_menu_bar: bool,
    pointer: ScreenPoint,
}

#[cfg(any(target_os = "macos", test))]
fn menu_bar_shown_over_window(sample: MenuBarSample) -> bool {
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

#[cfg(target_os = "macos")]
mod platform {
    use std::cell::RefCell;
    use std::ffi::c_void;
    use std::ptr::NonNull;
    use std::sync::Once;

    use crate::host_window::macos::ns_window_ptr;
    use block2::RcBlock;
    use objc2::rc::Retained;
    use objc2::runtime::{AnyObject, Bool};
    use objc2::{class, msg_send};
    use objc2_foundation::{MainThreadMarker, NSEdgeInsets, NSPoint, NSRect, NSString};

    use super::{MenuBarSample, ScreenPoint, ScreenRect};

    const MENU_CLASS: u32 = u32::from_be_bytes(*b"menu");
    const MENU_BAR_SHOWN: u32 = 2000;
    const MENU_BAR_HIDDEN: u32 = 2001;
    const NOT_HANDLED: i32 = -9874;

    #[repr(C)]
    struct EventTypeSpec {
        event_class: u32,
        event_kind: u32,
    }

    type Handler = extern "C" fn(*mut c_void, *mut c_void, *mut c_void) -> i32;

    #[link(name = "Carbon", kind = "framework")]
    unsafe extern "C" {
        fn GetApplicationEventTarget() -> *mut c_void;
        fn InstallEventHandler(
            target: *mut c_void,
            handler: Handler,
            count: u32,
            list: *const EventTypeSpec,
            data: *mut c_void,
            out: *mut *mut c_void,
        ) -> i32;
    }

    thread_local! {
        static CHANGED: RefCell<Option<Box<dyn Fn()>>> = const { RefCell::new(None) };
    }

    fn changed() {
        CHANGED.with(|changed| {
            if let Some(changed) = changed.borrow().as_ref() {
                changed();
            }
        });
    }

    fn changed_without_unwinding() {
        if std::panic::catch_unwind(changed).is_err() {
            log::error!("full screen: a menu bar listener panicked");
        }
    }

    extern "C" fn menu_bar_moved(_: *mut c_void, _: *mut c_void, _: *mut c_void) -> i32 {
        changed_without_unwinding();
        NOT_HANDLED
    }

    pub fn watch(on_change: impl Fn() + 'static) {
        if MainThreadMarker::new().is_none() {
            return;
        }
        CHANGED.with(|changed| *changed.borrow_mut() = Some(Box::new(on_change)));
        static ONCE: Once = Once::new();
        ONCE.call_once(|| {
            let kinds = [MENU_BAR_SHOWN, MENU_BAR_HIDDEN].map(|event_kind| EventTypeSpec {
                event_class: MENU_CLASS,
                event_kind,
            });
            let mut handler = std::ptr::null_mut();
            let status = unsafe {
                InstallEventHandler(
                    GetApplicationEventTarget(),
                    menu_bar_moved,
                    kinds.len() as u32,
                    kinds.as_ptr(),
                    std::ptr::null_mut(),
                    &mut handler,
                )
            };
            if status != 0 {
                log::warn!("full screen: menu bar events unavailable, InstallEventHandler returned {status}");
            }
            observe_space_changes();
        });
    }

    fn observe_space_changes() {
        let block = RcBlock::new(|_: NonNull<AnyObject>| changed_without_unwinding());
        crate::note_center::observe_forever(
            crate::note_center::Center::Workspace,
            "NSWorkspaceActiveSpaceDidChangeNotification",
            crate::note_center::Queue::Main,
            &block,
        );
    }

    fn always_visible_in_full_screen() -> bool {
        unsafe {
            let defaults: Option<Retained<AnyObject>> =
                msg_send![class!(NSUserDefaults), standardUserDefaults];
            let Some(defaults) = defaults else {
                return false;
            };
            let key = NSString::from_str("AppleMenuBarVisibleInFullscreen");
            let visible: Bool = msg_send![&*defaults, boolForKey: &*key];
            visible.as_bool()
        }
    }

    fn rect(rect: NSRect) -> ScreenRect {
        ScreenRect {
            x: rect.origin.x,
            y: rect.origin.y,
            width: rect.size.width,
            height: rect.size.height,
        }
    }

    pub fn on_active_space(window: &gpui::Window) -> bool {
        ns_window_ptr(window)
            .is_none_or(|ns_window| unsafe { msg_send![ns_window, isOnActiveSpace] })
    }

    pub fn shown_over(window: &gpui::Window) -> bool {
        if MainThreadMarker::new().is_none() {
            return false;
        }
        let Some(ns_window) = ns_window_ptr(window) else {
            return false;
        };
        let on_active_space: Bool = unsafe { msg_send![ns_window, isOnActiveSpace] };
        if !on_active_space.as_bool() {
            return false;
        }
        let screen: *mut AnyObject = unsafe { msg_send![ns_window, screen] };
        if screen.is_null() {
            return false;
        }
        let screen_frame: NSRect = unsafe { msg_send![screen, frame] };
        let window_frame: NSRect = unsafe { msg_send![ns_window, frame] };
        let safe_area: NSEdgeInsets = unsafe { msg_send![screen, safeAreaInsets] };
        let visible: Bool = unsafe { msg_send![class!(NSMenu), menuBarVisible] };
        let pointer: NSPoint = unsafe { msg_send![class!(NSEvent), mouseLocation] };
        let separate_spaces: Bool =
            unsafe { msg_send![class!(NSScreen), screensHaveSeparateSpaces] };
        let is_primary_screen =
            screen_frame.origin.x.abs() < 0.5 && screen_frame.origin.y.abs() < 0.5;
        super::menu_bar_shown_over_window(MenuBarSample {
            on_active_space: on_active_space.as_bool(),
            screen_frame: rect(screen_frame),
            window_frame: rect(window_frame),
            safe_area_top: safe_area.top,
            menu_bar_visible: visible.as_bool(),
            always_visible_in_full_screen: safe_area.top > 0.0 && always_visible_in_full_screen(),
            screen_has_menu_bar: separate_spaces.as_bool() || is_primary_screen,
            pointer: ScreenPoint {
                x: pointer.x,
                y: pointer.y,
            },
        })
    }
}

#[cfg(not(target_os = "macos"))]
mod platform {
    pub fn watch(_on_change: impl Fn() + 'static) {}

    pub fn shown_over(_window: &gpui::Window) -> bool {
        false
    }
}

#[cfg(target_os = "macos")]
pub use platform::on_active_space;
pub use platform::shown_over;

pub fn watch(coordinator: &crate::coordinator::AppCoordinator) {
    let me = coordinator.weak();
    platform::watch(move || {
        if let Some(me) = me.upgrade() {
            me.signal.emit(ardia_ui::host_data::HostTopics::MENU_BAR);
        }
    });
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
