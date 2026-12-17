use std::cell::RefCell;
use std::collections::HashMap;

use ardia_platform::HostWindowHandle;
use ardia_theme::layout::DEFAULT_WINDOW_CORNER_RADIUS;
use ardia_ui::WindowCorner;

use crate::host_window::CornerSample;

thread_local! {
    static WINDOWED: RefCell<HashMap<HostWindowHandle, f32>> = RefCell::new(HashMap::new());
}

fn plausible(radius: Option<f64>) -> Option<f32> {
    radius
        .filter(|radius| radius.is_finite() && (0.0..100.0).contains(radius))
        .map(|radius| radius as f32)
}

fn corner_of(sample: CornerSample, windowed: &mut HashMap<HostWindowHandle, f32>) -> WindowCorner {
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
    windowed.insert(sample.window, radius);
    WindowCorner::same(radius)
}

pub fn corner(window: &gpui::Window) -> Option<WindowCorner> {
    let sample = crate::host_window::corner_sample(window)?;
    Some(WINDOWED.with(|windowed| corner_of(sample, &mut windowed.borrow_mut())))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(window: usize, square_now: bool, radius: Option<f64>) -> CornerSample {
        CornerSample {
            window: HostWindowHandle::from_raw(window),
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
        let maximized = CornerSample {
            window: HostWindowHandle::from_raw(5),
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
                CornerSample {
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
    fn linux_windows_cache_distinct_corners_and_square_when_maximized_or_tiled() {
        let mut windowed = HashMap::new();
        let first = HostWindowHandle::from_raw(1001);
        let second = HostWindowHandle::from_raw(1002);

        let first_floating = crate::host_window::linux_corner_sample(
            first,
            false,
            false,
            gpui::Decorations::Client {
                tiling: gpui::Tiling::default(),
            },
        );
        let second_floating = CornerSample {
            radius: Some(12.0),
            ..crate::host_window::linux_corner_sample(
                second,
                false,
                false,
                gpui::Decorations::Client {
                    tiling: gpui::Tiling::default(),
                },
            )
        };
        assert_eq!(
            corner_of(first_floating, &mut windowed),
            WindowCorner::same(DEFAULT_WINDOW_CORNER_RADIUS)
        );
        assert_eq!(
            corner_of(second_floating, &mut windowed),
            WindowCorner::same(12.0)
        );

        let first_maximized = crate::host_window::linux_corner_sample(
            first,
            false,
            true,
            gpui::Decorations::Client {
                tiling: gpui::Tiling::default(),
            },
        );
        assert_eq!(
            corner_of(first_maximized, &mut windowed),
            WindowCorner {
                current: 0.0,
                windowed: DEFAULT_WINDOW_CORNER_RADIUS,
            }
        );

        let second_tiled = crate::host_window::linux_corner_sample(
            second,
            false,
            false,
            gpui::Decorations::Client {
                tiling: gpui::Tiling {
                    right: true,
                    ..gpui::Tiling::default()
                },
            },
        );
        assert_eq!(
            corner_of(second_tiled, &mut windowed),
            WindowCorner {
                current: 0.0,
                windowed: 12.0,
            }
        );
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn windows_11_rounds_8_points_and_windows_10_stays_square() {
        assert_eq!(crate::host_window::windows::windowed_radius(22000), 8.0);
        assert_eq!(crate::host_window::windows::windowed_radius(26100), 8.0);
        assert_eq!(crate::host_window::windows::windowed_radius(19045), 0.0);
        assert!(crate::host_window::windows::build() > 0);
    }
}
