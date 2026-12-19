use gpui::{Point, point};
use wayland_client::protocol::wl_pointer::Axis;

use crate::linux::SCROLL_LINES;

const WHEEL_AXIS_STEP: f32 = 10.0;

#[derive(Default)]
pub(crate) struct WheelScroll {
    horizontal: WheelAxis,
    vertical: WheelAxis,
}

#[derive(Default)]
pub(crate) struct WheelAxis {
    motion: Option<f32>,
    has_value120: bool,
    partial_motion: f32,
}

impl WheelAxis {
    pub(crate) fn add_motion(&mut self, delta: f32) {
        *self.motion.get_or_insert(0.0) += delta;
    }

    pub(crate) fn mark_value120(&mut self) {
        self.has_value120 = true;
    }

    pub(crate) fn stop(&mut self) {
        self.partial_motion = 0.0;
    }

    fn frame(&mut self, notch_lines: Option<f32>) -> Option<f32> {
        let motion = self.motion.take();
        if std::mem::take(&mut self.has_value120) {
            self.stop();
            return notch_lines;
        }
        let Some(motion) = motion else {
            return notch_lines;
        };
        if motion * self.partial_motion < 0.0 {
            self.stop();
        }
        let counted_motion = notch_lines.unwrap_or_default() / SCROLL_LINES * WHEEL_AXIS_STEP;
        if motion == counted_motion {
            return notch_lines;
        }
        let total = self.partial_motion + motion;
        if counted_motion != 0.0 {
            let completes_partial = motion.signum() == counted_motion.signum()
                && motion.abs() < counted_motion.abs()
                && total.abs() >= counted_motion.abs();
            if !completes_partial {
                self.stop();
                return notch_lines;
            }
        }
        self.partial_motion = total % WHEEL_AXIS_STEP;
        Some(motion / WHEEL_AXIS_STEP * SCROLL_LINES)
    }
}

impl WheelScroll {
    pub(crate) fn axis(&mut self, axis: Axis) -> &mut WheelAxis {
        match axis {
            Axis::VerticalScroll => &mut self.vertical,
            Axis::HorizontalScroll => &mut self.horizontal,
            _ => unreachable!(),
        }
    }

    pub(crate) fn stop(&mut self) {
        self.horizontal.stop();
        self.vertical.stop();
    }

    pub(crate) fn frame(&mut self, notch_lines: Option<Point<f32>>) -> Option<Point<f32>> {
        let x = self.horizontal.frame(notch_lines.map(|lines| lines.x));
        let y = self.vertical.frame(notch_lines.map(|lines| lines.y));
        if x.is_none() && y.is_none() {
            return None;
        }
        Some(point(x.unwrap_or_default(), y.unwrap_or_default()))
    }
}

#[cfg(test)]
mod tests {
    use gpui::{Point, point};

    use super::{Axis, WheelScroll};
    use crate::linux::SCROLL_LINES;

    fn wheel_frame(
        wheel: &mut WheelScroll,
        discrete: Option<i32>,
        value120: Option<i32>,
        value: f64,
    ) -> Option<Point<f32>> {
        let mut lines = None;
        if let Some(discrete) = discrete {
            lines = Some(point(0.0, -(discrete as f32) * SCROLL_LINES));
        }
        if let Some(value120) = value120 {
            lines = Some(point(0.0, -(value120 as f32) / 120.0 * SCROLL_LINES));
            wheel.axis(Axis::VerticalScroll).mark_value120();
        }
        if value != 0.0 {
            wheel.axis(Axis::VerticalScroll).add_motion(-(value as f32));
        }
        wheel.frame(lines)
    }

    #[test]
    fn every_wslg_wheel_notch_scrolls_even_when_its_count_is_zero() {
        let frames = [
            (0, -10.0),
            (-1, -10.0),
            (-1, -10.0),
            (0, 9.0),
            (1, 10.0),
            (1, 10.0),
            (1, 9.0),
            (1, 10.0),
        ];
        let mut wheel = WheelScroll::default();
        for (discrete, value) in frames {
            let lines = wheel_frame(&mut wheel, Some(discrete), None, value)
                .expect("a wheel frame scrolls");
            assert!(
                (lines.y + value as f32 * 0.3).abs() < 1e-4,
                "notch {discrete}/{value} scrolled {lines:?}"
            );
        }
    }

    #[test]
    fn a_high_resolution_wheel_scrolls_each_part_of_a_notch_once() {
        let mut wheel = WheelScroll::default();
        let total: f32 = [(0, 3.0), (0, 3.0), (0, 2.0), (1, 2.0)]
            .into_iter()
            .filter_map(|(discrete, value)| wheel_frame(&mut wheel, Some(discrete), None, value))
            .map(|lines| lines.y)
            .sum();
        assert!(
            (total + SCROLL_LINES).abs() < 1e-4,
            "one notch down scrolled {total} lines"
        );
    }

    #[test]
    fn a_count_on_one_axis_does_not_hide_motion_on_the_other() {
        let mut wheel = WheelScroll::default();
        wheel.axis(Axis::VerticalScroll).add_motion(-10.0);
        wheel.axis(Axis::HorizontalScroll).add_motion(-3.0);
        let lines = wheel.frame(Some(point(0.0, -SCROLL_LINES))).unwrap();
        assert!((lines.x + 0.9).abs() < 1e-4);
        assert_eq!(lines.y, -SCROLL_LINES);

        wheel.axis(Axis::VerticalScroll).add_motion(-15.0);
        wheel.axis(Axis::HorizontalScroll).add_motion(-7.0);
        let lines = wheel
            .frame(Some(point(-SCROLL_LINES, -SCROLL_LINES)))
            .unwrap();
        assert!((lines.x + 2.1).abs() < 1e-4);
        assert_eq!(lines.y, -SCROLL_LINES);
    }

    #[test]
    fn exact_values_only_override_their_own_axis() {
        let mut wheel = WheelScroll::default();
        wheel.axis(Axis::HorizontalScroll).mark_value120();
        wheel.axis(Axis::HorizontalScroll).add_motion(7.5);
        wheel.axis(Axis::VerticalScroll).add_motion(5.0);
        assert_eq!(
            wheel.frame(Some(point(SCROLL_LINES / 2.0, 0.0))),
            Some(point(SCROLL_LINES / 2.0, SCROLL_LINES / 2.0))
        );
    }

    #[test]
    fn a_stopped_axis_returns_to_counts_without_interrupting_the_other() {
        let mut wheel = WheelScroll::default();
        wheel.axis(Axis::HorizontalScroll).add_motion(5.0);
        wheel.axis(Axis::VerticalScroll).add_motion(5.0);
        assert_eq!(wheel.frame(None), Some(point(1.5, 1.5)));

        wheel.axis(Axis::VerticalScroll).stop();
        wheel.axis(Axis::HorizontalScroll).add_motion(5.0);
        wheel.axis(Axis::VerticalScroll).add_motion(5.0);
        assert_eq!(
            wheel.frame(Some(point(SCROLL_LINES, SCROLL_LINES))),
            Some(point(1.5, SCROLL_LINES))
        );

        wheel.axis(Axis::HorizontalScroll).add_motion(5.0);
        assert_eq!(wheel.frame(None), Some(point(1.5, 0.0)));
        wheel.stop();
        wheel.axis(Axis::HorizontalScroll).add_motion(5.0);
        assert_eq!(
            wheel.frame(Some(point(SCROLL_LINES, 0.0))),
            Some(point(SCROLL_LINES, 0.0))
        );
    }

    #[test]
    fn a_whole_notch_after_partial_motion_keeps_its_count_without_axis_stop() {
        let mut wheel = WheelScroll::default();
        let partial = wheel_frame(&mut wheel, Some(0), None, 3.0).unwrap();
        assert!((partial.y + 0.9).abs() < 1e-4);
        for value in [15.0, 7.0] {
            assert_eq!(
                wheel_frame(&mut wheel, Some(1), None, value),
                Some(point(0.0, -SCROLL_LINES))
            );
        }
    }

    #[test]
    fn a_completed_fraction_does_not_change_the_next_notch() {
        let mut wheel = WheelScroll::default();
        let start = wheel_frame(&mut wheel, Some(0), None, 3.0).unwrap();
        let end = wheel_frame(&mut wheel, Some(1), None, 7.0).unwrap();
        assert!((start.y + end.y + SCROLL_LINES).abs() < 1e-4);
        assert_eq!(
            wheel_frame(&mut wheel, Some(1), None, 7.0),
            Some(point(0.0, -SCROLL_LINES))
        );
    }

    #[test]
    fn whole_notches_keep_their_count() {
        let mut wheel = WheelScroll::default();
        for _ in 0..3 {
            assert_eq!(
                wheel_frame(&mut wheel, Some(1), None, 15.0),
                Some(point(0.0, -SCROLL_LINES))
            );
        }
    }

    #[test]
    fn exact_notches_override_motion_only_for_their_frame() {
        let mut wheel = WheelScroll::default();
        wheel.axis(Axis::HorizontalScroll).add_motion(6.0);
        wheel.axis(Axis::HorizontalScroll).add_motion(4.0);
        assert_eq!(wheel.frame(None), Some(point(SCROLL_LINES, 0.0)));
        assert_eq!(
            wheel_frame(&mut wheel, None, Some(60), 7.5),
            Some(point(0.0, -SCROLL_LINES / 2.0))
        );
        assert_eq!(
            wheel_frame(&mut wheel, None, Some(0), 1.0),
            Some(point(0.0, 0.0))
        );
        assert_eq!(
            wheel_frame(&mut wheel, Some(0), None, 10.0),
            Some(point(0.0, -SCROLL_LINES))
        );
        assert_eq!(wheel.frame(None), None);
    }
}
