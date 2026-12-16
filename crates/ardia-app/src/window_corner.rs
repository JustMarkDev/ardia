use std::cell::RefCell;
use std::collections::HashMap;

use ardia_theme::layout::DEFAULT_WINDOW_CORNER_RADIUS;
use ardia_ui::WindowCorner;

#[derive(Clone, Copy, Debug, PartialEq)]
struct Sample {
    window: usize,
    square_now: bool,
    radius: Option<f64>,
    windowed_radius: Option<f64>,
}

thread_local! {
    static WINDOWED: RefCell<HashMap<usize, f32>> = RefCell::new(HashMap::new());
}

fn plausible(radius: Option<f64>) -> Option<f32> {
    radius
        .filter(|radius| radius.is_finite() && (0.0..100.0).contains(radius))
        .map(|radius| radius as f32)
}

fn corner_of(sample: Sample, windowed: &mut HashMap<usize, f32>) -> WindowCorner {
    if sample.square_now {
        let kept = windowed
            .get(&sample.window)
            .copied()
            .or_else(|| plausible(sample.windowed_radius))
            .unwrap_or(DEFAULT_WINDOW_CORNER_RADIUS);
        return WindowCorner {
            current: 0.0,
            windowed: kept,
        };
    }
    let radius = plausible(sample.radius).unwrap_or(DEFAULT_WINDOW_CORNER_RADIUS);
    let page = plausible(sample.windowed_radius).unwrap_or(radius);
    windowed.insert(sample.window, page);
    WindowCorner {
        current: radius,
        windowed: page,
    }
}

pub fn corner(window: &gpui::Window) -> Option<WindowCorner> {
    let sample = platform::sample(window)?;
    Some(WINDOWED.with(|windowed| corner_of(sample, &mut windowed.borrow_mut())))
}

#[cfg(target_os = "macos")]
mod platform {
    use objc2::rc::Retained;
    use objc2::runtime::{AnyObject, Bool};
    use objc2::{msg_send, sel};
    use objc2_foundation::MainThreadMarker;
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};

    use super::Sample;

    const FULL_SCREEN_MASK: usize = 1 << 14;

    fn effective_radius(view: &AnyObject) -> Option<f64> {
        unsafe {
            let answers: Bool = msg_send![view, respondsToSelector: sel!(effectiveCornerRadii)];
            if !answers.as_bool() {
                return None;
            }
            let radii: Option<Retained<AnyObject>> = msg_send![view, effectiveCornerRadii];
            let radii = radii?;
            let left: f64 = msg_send![&*radii, bottomLeft];
            let right: f64 = msg_send![&*radii, bottomRight];
            Some(left.max(right))
        }
    }

    pub(super) fn sample(window: &gpui::Window) -> Option<Sample> {
        MainThreadMarker::new()?;
        let handle = HasWindowHandle::window_handle(window).ok()?;
        let RawWindowHandle::AppKit(appkit) = handle.as_raw() else {
            return None;
        };
        let view = appkit.ns_view.as_ptr().cast::<AnyObject>();
        unsafe {
            let ns_window: *mut AnyObject = msg_send![view, window];
            let ns_window = ns_window.as_ref()?;
            let style: usize = msg_send![ns_window, styleMask];
            let content: *mut AnyObject = msg_send![ns_window, contentView];
            let content = content.as_ref();
            let frame = content.and_then(|content| {
                let frame: *mut AnyObject = msg_send![content, superview];
                frame.as_ref()
            });
            let radius = content
                .and_then(effective_radius)
                .or_else(|| frame.and_then(effective_radius));
            Some(Sample {
                window: std::ptr::from_ref(ns_window) as usize,
                square_now: style & FULL_SCREEN_MASK != 0,
                radius,
                windowed_radius: None,
            })
        }
    }
}

#[cfg(target_os = "windows")]
mod platform {
    use std::sync::OnceLock;

    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use windows_sys::Win32::Foundation::HWND;
    use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
    use windows_sys::Win32::UI::WindowsAndMessaging::IsZoomed;

    use super::{DEFAULT_WINDOW_CORNER_RADIUS, Sample};

    const FIRST_ROUNDED_BUILD: u32 = 22000;
    const ROUNDED_RADIUS: f64 = 8.0;

    type IsWindowArranged = unsafe extern "system" fn(HWND) -> i32;

    pub(super) fn windowed_radius(build: u32) -> f64 {
        if build >= FIRST_ROUNDED_BUILD {
            ROUNDED_RADIUS
        } else {
            0.0
        }
    }

    pub(super) fn page_radius(build: u32) -> f64 {
        if build >= FIRST_ROUNDED_BUILD {
            f64::from(DEFAULT_WINDOW_CORNER_RADIUS)
        } else {
            0.0
        }
    }

    pub(super) fn build() -> u32 {
        static BUILD: OnceLock<u32> = OnceLock::new();
        *BUILD.get_or_init(|| {
            windows_registry::LOCAL_MACHINE
                .open(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion")
                .and_then(|key| key.get_string("CurrentBuildNumber"))
                .ok()
                .and_then(|build| build.trim().parse().ok())
                .unwrap_or(0)
        })
    }

    fn is_window_arranged() -> Option<IsWindowArranged> {
        static FOUND: OnceLock<Option<usize>> = OnceLock::new();
        let address = *FOUND.get_or_init(|| unsafe {
            let user32 = GetModuleHandleW(windows_sys::w!("user32.dll"));
            if user32.is_null() {
                return None;
            }
            GetProcAddress(user32, windows_sys::s!("IsWindowArranged")).map(|found| found as usize)
        });
        address.map(|address| unsafe { std::mem::transmute::<usize, IsWindowArranged>(address) })
    }

    fn snapped_or_maximized(hwnd: HWND) -> bool {
        unsafe {
            IsZoomed(hwnd) != 0 || is_window_arranged().is_some_and(|arranged| arranged(hwnd) != 0)
        }
    }

    pub(super) fn sample(window: &gpui::Window) -> Option<Sample> {
        let hwnd = HasWindowHandle::window_handle(window)
            .ok()
            .and_then(|handle| match handle.as_raw() {
                RawWindowHandle::Win32(win32) => Some(win32.hwnd.get() as HWND),
                _ => None,
            });
        let build = build();
        let windowed = windowed_radius(build);
        let square_now = window.is_fullscreen()
            || window.is_maximized()
            || hwnd.is_some_and(snapped_or_maximized);
        Some(Sample {
            window: hwnd.map_or(0, |hwnd| hwnd as usize),
            square_now,
            radius: Some(windowed),
            windowed_radius: Some(page_radius(build)),
        })
    }
}

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
mod platform {
    pub(super) fn sample(window: &gpui::Window) -> Option<super::Sample> {
        Some(super::Sample {
            window: 0,
            square_now: window.is_fullscreen(),
            radius: None,
            windowed_radius: None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(window: usize, square_now: bool, radius: Option<f64>) -> Sample {
        Sample {
            window,
            square_now,
            radius,
            windowed_radius: None,
        }
    }

    #[test]
    fn each_window_keeps_its_own_windowed_corner_for_full_screen() {
        let mut windowed = HashMap::new();
        assert_eq!(
            corner_of(sample(1, false, Some(16.0)), &mut windowed),
            WindowCorner::same(16.0)
        );
        assert_eq!(
            corner_of(sample(2, false, Some(26.0)), &mut windowed),
            WindowCorner::same(26.0)
        );
        assert_eq!(
            corner_of(sample(1, true, Some(0.0)), &mut windowed),
            WindowCorner {
                current: 0.0,
                windowed: 16.0
            }
        );
        assert_eq!(
            corner_of(sample(2, true, None), &mut windowed),
            WindowCorner {
                current: 0.0,
                windowed: 26.0
            }
        );
        assert_eq!(
            corner_of(sample(1, false, Some(12.0)), &mut windowed),
            WindowCorner::same(12.0)
        );
        assert_eq!(
            corner_of(sample(1, true, None), &mut windowed),
            WindowCorner {
                current: 0.0,
                windowed: 12.0
            }
        );
    }

    #[test]
    fn an_unreadable_corner_falls_back_to_16_points() {
        let mut windowed = HashMap::new();
        for radius in [None, Some(f64::NAN), Some(-4.0), Some(400.0)] {
            assert_eq!(
                corner_of(sample(7, false, radius), &mut windowed),
                WindowCorner::same(16.0),
                "{radius:?}"
            );
        }
        assert_eq!(
            corner_of(sample(8, true, None), &mut windowed),
            WindowCorner {
                current: 0.0,
                windowed: 16.0
            }
        );
        assert_eq!(
            corner_of(sample(9, false, Some(0.0)), &mut windowed),
            WindowCorner::same(0.0)
        );
    }

    #[test]
    fn a_window_first_seen_square_keeps_the_platform_windowed_corner() {
        let mut windowed = HashMap::new();
        let maximized = Sample {
            window: 5,
            square_now: true,
            radius: Some(8.0),
            windowed_radius: Some(8.0),
        };
        assert_eq!(
            corner_of(maximized, &mut windowed),
            WindowCorner {
                current: 0.0,
                windowed: 8.0
            }
        );
        assert_eq!(
            corner_of(
                Sample {
                    square_now: false,
                    ..maximized
                },
                &mut windowed
            ),
            WindowCorner::same(8.0)
        );
        assert_eq!(
            corner_of(maximized, &mut windowed),
            WindowCorner {
                current: 0.0,
                windowed: 8.0
            }
        );
    }

    #[test]
    fn the_outer_window_edge_and_the_nested_page_corner_keep_separate_radii() {
        let mut windowed = HashMap::new();
        let sample = Sample {
            window: 11,
            square_now: false,
            radius: Some(8.0),
            windowed_radius: Some(16.0),
        };
        assert_eq!(
            corner_of(sample, &mut windowed),
            WindowCorner {
                current: 8.0,
                windowed: 16.0
            }
        );
        assert_eq!(
            corner_of(
                Sample {
                    square_now: true,
                    ..sample
                },
                &mut windowed
            ),
            WindowCorner {
                current: 0.0,
                windowed: 16.0
            }
        );
        assert_eq!(
            corner_of(sample, &mut windowed),
            WindowCorner {
                current: 8.0,
                windowed: 16.0
            }
        );
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn windows_11_rounds_8_points_and_nests_16_point_pages_while_windows_10_stays_square() {
        assert_eq!(platform::windowed_radius(22000), 8.0);
        assert_eq!(platform::windowed_radius(26100), 8.0);
        assert_eq!(
            platform::page_radius(22000),
            f64::from(DEFAULT_WINDOW_CORNER_RADIUS)
        );
        assert_eq!(
            platform::page_radius(26100),
            f64::from(DEFAULT_WINDOW_CORNER_RADIUS)
        );
        assert_eq!(platform::windowed_radius(19045), 0.0);
        assert_eq!(platform::page_radius(19045), 0.0);
        assert!(platform::build() > 0);
    }
}
