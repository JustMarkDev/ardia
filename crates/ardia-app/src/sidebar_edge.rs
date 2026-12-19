use ardia_ui::sidebar::edge_peek::{ScreenEdge, SidebarEdgeWatch};

pub const REACH: f64 = 24.0;
pub const CROSSING_REACH: f64 = 96.0;
pub const RETURN_WITHIN: f64 = 0.7;

pub fn window_needs_global(
    active: bool,
    visible: bool,
    over: bool,
    hold: f32,
    beside_edge: bool,
) -> bool {
    visible && (active || over || hold > 0.0 || beside_edge)
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Frame {
    pub min_x: f64,
    pub min_y: f64,
    pub max_x: f64,
    pub max_y: f64,
}

impl Frame {
    pub fn contains(&self, x: f64, y: f64) -> bool {
        x >= self.min_x && x < self.max_x && y >= self.min_y && y < self.max_y
    }

    pub fn holds(&self, other: Frame) -> bool {
        other.min_x >= self.min_x
            && other.min_y >= self.min_y
            && other.max_x <= self.max_x
            && other.max_y <= self.max_y
    }

    pub fn inset(&self, by: f64) -> Frame {
        Frame {
            min_x: self.min_x + by,
            min_y: self.min_y + by,
            max_x: self.max_x - by,
            max_y: self.max_y - by,
        }
    }

    fn encloses(&self, other: Frame) -> bool {
        self.min_x < other.min_x
            && self.min_y < other.min_y
            && self.max_x > other.max_x
            && self.max_y > other.max_y
    }
}

pub const SLACK_BUNDLE: &str = "com.tinyspeck.slackmacgap";
const MENU_BAR_LAYER: i64 = 24;
const NORMAL_LAYER: i64 = 0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ScreenOverlay {
    pub bounds: Frame,
    pub layer: i64,
    pub from_slack: bool,
    pub capturable: bool,
}

impl ScreenOverlay {
    pub fn passes_over(
        &self,
        x: f64,
        y: f64,
        displays: &[Frame],
        windows: &[Frame],
        margin: f64,
    ) -> bool {
        if !self.from_slack || !self.bounds.contains(x, y) {
            return false;
        }
        let rings = |frame: &Frame| frame.contains(x, y) && self.bounds.holds(frame.inset(margin));
        if self.layer > MENU_BAR_LAYER {
            return displays.iter().any(rings) || windows.iter().any(rings);
        }
        if self.layer <= NORMAL_LAYER && self.capturable {
            return false;
        }
        windows.iter().any(|frame| {
            rings(frame) && self.bounds.encloses(*frame) && frame.inset(-margin).holds(self.bounds)
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EdgeHit {
    Miss,
    Over,
    ThroughOverlay,
}

impl EdgeHit {
    pub fn over(self) -> bool {
        self != EdgeHit::Miss
    }

    fn of(through_overlay: bool) -> EdgeHit {
        if through_overlay {
            EdgeHit::ThroughOverlay
        } else {
            EdgeHit::Over
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ScreenEdgeCrossing {
    was_inside: bool,
    left_at: Option<f64>,
}

impl ScreenEdgeCrossing {
    pub fn awaiting_return(&self, time: f64) -> bool {
        self.left_at.is_some_and(|at| time - at <= RETURN_WITHIN)
    }

    pub fn track(&mut self, past: f64, time: f64) -> Option<ScreenEdge> {
        let inside = past <= 0.0;
        let was_inside = std::mem::replace(&mut self.was_inside, inside);
        if !inside {
            if past > CROSSING_REACH {
                self.left_at = None;
            }
            if !was_inside {
                return None;
            }
            if past <= CROSSING_REACH {
                self.left_at = Some(time);
            }
            return Some(ScreenEdge::Crossed);
        }
        let since = self.left_at.take()?;
        (time - since <= RETURN_WITHIN && past >= -CROSSING_REACH).then_some(ScreenEdge::Returned)
    }
}

pub fn in_rows(y: f64, frame: Frame) -> bool {
    y >= frame.min_y && y < frame.max_y
}

pub fn in_column(x: f64, frame: Frame, hold: f64, trailing: bool) -> bool {
    if trailing {
        x >= frame.max_x - hold
    } else {
        x < frame.min_x + hold
    }
}

pub fn in_band(x: f64, frame: Frame, hold: f64, trailing: bool) -> bool {
    if trailing {
        x < frame.max_x && x >= frame.max_x - hold
    } else {
        x >= frame.min_x && x < frame.min_x + hold
    }
}

pub fn beyond_edge(x: f64, frame: Frame, screen: Frame, trailing: bool) -> bool {
    if trailing {
        x >= frame.max_x && x < screen.max_x.min(frame.max_x + REACH)
    } else {
        x < frame.min_x && x >= screen.min_x.max(frame.min_x - REACH)
    }
}

pub fn beside_screen_edge(frame: Frame, screen: Frame, trailing: bool) -> bool {
    let gap = if trailing {
        screen.max_x - frame.max_x
    } else {
        frame.min_x - screen.min_x
    };
    gap <= REACH
}

pub fn sidebar_side_at_screen_edge(frame: Frame, screen: Frame, trailing: bool) -> bool {
    let inside = if trailing {
        frame.max_x <= screen.max_x
    } else {
        frame.min_x >= screen.min_x
    };
    inside && beside_screen_edge(frame, screen, trailing)
}

pub fn screen_edge_x(screen: Frame, trailing: bool) -> f64 {
    if trailing {
        screen.max_x - 1.0
    } else {
        screen.min_x
    }
}

pub fn past_screen_edge(x: f64, screen: Frame, trailing: bool) -> f64 {
    let edge = screen_edge_x(screen, trailing);
    if trailing {
        x.floor() - edge
    } else {
        edge - x.floor()
    }
}

pub fn inside_edge(frame: Frame, trailing: bool, y: f64) -> (f64, f64) {
    (
        if trailing {
            frame.max_x - 1.0
        } else {
            frame.min_x + 1.0
        },
        y,
    )
}

pub fn root_point(x: f64, y: f64, frame: Frame) -> [f32; 2] {
    [(x - frame.min_x) as f32, (frame.max_y - y) as f32]
}

pub trait Probe {
    fn ours_at(&self, x: f64, y: f64) -> bool;
    fn passed_overlay(&self) -> bool;
    fn another_of_ours_at(&self, x: f64, y: f64) -> bool;
    fn app_active(&self) -> bool;
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Placement {
    pub frame: Frame,
    pub screen: Frame,
    pub hold: f64,
    pub strip: f64,
    pub trailing: bool,
}

pub fn is_over(x: f64, y: f64, at: Placement, holding: bool, probe: Option<&dyn Probe>) -> bool {
    edge_hit(x, y, at, holding, probe).over()
}

pub fn edge_hit(
    x: f64,
    y: f64,
    at: Placement,
    holding: bool,
    probe: Option<&dyn Probe>,
) -> EdgeHit {
    let Placement {
        frame,
        screen,
        hold,
        strip,
        trailing,
    } = at;
    let slack = if holding { REACH } else { 0.0 };
    if y < frame.min_y - slack || y >= frame.max_y + slack {
        return EdgeHit::Miss;
    }
    let inside_y = y.max(frame.min_y).min(frame.max_y - 1.0);
    let in_hold = in_band(x, frame, hold, trailing);
    let in_strip = !in_hold && probe.is_some() && in_band(x, frame, strip, trailing);
    if in_hold || in_strip {
        let Some(probe) = probe else {
            return EdgeHit::Over;
        };
        if !probe.ours_at(x, inside_y) {
            return EdgeHit::Miss;
        }
        let through = probe.passed_overlay();
        if in_strip && !through {
            return EdgeHit::Miss;
        }
        if inside_y != y && probe.another_of_ours_at(x, y) {
            return EdgeHit::Miss;
        }
        return EdgeHit::of(through);
    }
    if !beyond_edge(x, frame, screen, trailing) {
        return EdgeHit::Miss;
    }
    let Some(probe) = probe else {
        return EdgeHit::Over;
    };
    let (edge_x, edge_y) = inside_edge(frame, trailing, inside_y);
    if !probe.ours_at(edge_x, edge_y) {
        return EdgeHit::Miss;
    }
    let through = probe.passed_overlay();
    if probe.another_of_ours_at(x, y)
        || !(probe.app_active() || beside_screen_edge(frame, screen, trailing))
    {
        return EdgeHit::Miss;
    }
    EdgeHit::of(through)
}

pub fn watch_hold(watch: &SidebarEdgeWatch) -> f64 {
    f64::from(watch.hold.max(0.0))
}

pub use crate::platform::sidebar_edge::*;

#[cfg(test)]
mod tests {
    use super::*;

    const SCREEN: Frame = Frame {
        min_x: 0.0,
        min_y: 0.0,
        max_x: 1512.0,
        max_y: 982.0,
    };

    fn placed(min_x: f64, hold: f64) -> Placement {
        Placement {
            frame: Frame {
                min_x,
                min_y: 100.0,
                max_x: min_x + 1000.0,
                max_y: 800.0,
            },
            screen: SCREEN,
            hold,
            strip: 3.0,
            trailing: false,
        }
    }

    #[derive(Clone, Copy)]
    struct Fake {
        ours: bool,
        other: bool,
        active: bool,
        overlay: bool,
    }

    impl Probe for Fake {
        fn ours_at(&self, _: f64, _: f64) -> bool {
            self.ours
        }
        fn passed_overlay(&self) -> bool {
            self.overlay
        }
        fn another_of_ours_at(&self, _: f64, _: f64) -> bool {
            self.other
        }
        fn app_active(&self) -> bool {
            self.active
        }
    }

    #[test]
    fn the_watch_reaches_twenty_four_points_beyond_the_window_edge() {
        let at = placed(200.0, 3.0);
        assert!(is_over(200.0, 300.0, at, false, None));
        assert!(is_over(202.9, 300.0, at, false, None));
        assert!(!is_over(203.0, 300.0, at, false, None));
        assert!(is_over(176.0, 300.0, at, false, None));
        assert!(!is_over(175.9, 300.0, at, false, None));
        let at_screen = placed(0.0, 3.0);
        assert!(!is_over(-1.0, 300.0, at_screen, false, None));
    }

    #[test]
    fn holding_adds_twenty_four_points_of_vertical_slack() {
        let at = placed(200.0, 239.0);
        assert!(!is_over(300.0, 99.0, at, false, None));
        assert!(is_over(300.0, 77.0, at, true, None));
        assert!(!is_over(300.0, 75.9, at, true, None));
        assert!(is_over(300.0, 823.0, at, true, None));
        assert!(!is_over(300.0, 824.0, at, true, None));
        assert!(!is_over(439.0, 300.0, at, true, None));
    }

    #[test]
    fn beyond_the_edge_needs_the_app_active_or_the_window_at_the_screen_edge() {
        let inactive = Fake {
            ours: true,
            other: false,
            active: false,
            overlay: false,
        };
        assert!(!is_over(
            180.0,
            300.0,
            placed(200.0, 3.0),
            false,
            Some(&inactive)
        ));
        assert!(is_over(
            5.0,
            300.0,
            placed(10.0, 3.0),
            false,
            Some(&inactive)
        ));
        let active = Fake {
            active: true,
            ..inactive
        };
        assert!(is_over(
            180.0,
            300.0,
            placed(200.0, 3.0),
            false,
            Some(&active)
        ));
        let covered = Fake {
            ours: false,
            ..active
        };
        assert!(!is_over(
            201.0,
            300.0,
            placed(200.0, 3.0),
            false,
            Some(&covered)
        ));
        let over_other = Fake {
            other: true,
            ..active
        };
        assert!(!is_over(
            180.0,
            300.0,
            placed(200.0, 3.0),
            false,
            Some(&over_other)
        ));
    }

    const DISPLAY: Frame = Frame {
        min_x: 0.0,
        min_y: 0.0,
        max_x: 1920.0,
        max_y: 1080.0,
    };
    const ARDIA: Frame = Frame {
        min_x: 0.0,
        min_y: 120.0,
        max_x: 1000.0,
        max_y: 820.0,
    };

    fn rect(x: f64, y: f64, width: f64, height: f64) -> Frame {
        Frame {
            min_x: x,
            min_y: y,
            max_x: x + width,
            max_y: y + height,
        }
    }

    fn over(bounds: Frame, layer: i64, from_slack: bool, capturable: bool) -> bool {
        ScreenOverlay {
            bounds,
            layer,
            from_slack,
            capturable,
        }
        .passes_over(1.0, 400.0, &[DISPLAY], &[ARDIA], REACH)
    }

    #[test]
    fn a_screen_share_border_around_the_display_is_passed_through() {
        assert!(over(DISPLAY, 1000, true, false));
    }

    #[test]
    fn slacks_border_around_a_shared_ardia_window_is_passed_through() {
        assert!(over(ARDIA.inset(-4.0), 0, true, false));
    }

    #[test]
    fn an_ordinary_window_over_the_edge_still_blocks() {
        assert!(!over(rect(0.0, 0.0, 200.0, 1080.0), 1000, true, false));
        assert!(!over(DISPLAY, 0, true, false));
        assert!(!over(rect(0.0, 0.0, 1200.0, 1080.0), 0, true, false));
    }

    #[test]
    fn another_apps_panel_over_the_edge_still_blocks() {
        assert!(!over(DISPLAY, 1000, false, false));
        assert!(!over(ARDIA, 1000, false, false));
        assert!(!over(ARDIA.inset(-4.0), 0, false, false));
    }

    #[test]
    fn an_overlay_that_misses_the_pointer_is_not_passed_through() {
        assert!(!over(rect(1920.0, 0.0, 1920.0, 1080.0), 1000, true, false));
        assert!(!over(DISPLAY.inset(8.0), 1000, true, false));
    }

    #[test]
    fn a_slack_window_the_same_size_as_ardia_still_blocks() {
        assert!(!over(ARDIA, 0, true, false));
        assert!(!over(ARDIA, 0, true, true));
        assert!(!over(ARDIA, 3, true, false));
    }

    #[test]
    fn an_ordinary_slack_window_hugging_ardia_that_the_share_would_capture_still_blocks() {
        assert!(!over(ARDIA.inset(-4.0), 0, true, true));
        assert!(!over(ARDIA.inset(-20.0), 0, true, true));
    }

    #[test]
    fn a_border_left_out_of_the_share_or_floating_above_windows_is_passed_through() {
        assert!(over(ARDIA.inset(-4.0), 0, true, false));
        assert!(over(ARDIA.inset(-4.0), 3, true, true));
    }

    #[test]
    fn a_border_open_on_one_side_of_ardia_still_blocks() {
        let open = rect(
            ARDIA.min_x,
            ARDIA.min_y - 4.0,
            ARDIA.max_x - ARDIA.min_x + 4.0,
            ARDIA.max_y - ARDIA.min_y + 8.0,
        );
        assert!(!over(open, 0, true, false));
    }

    #[test]
    fn the_reveal_strip_counts_only_through_a_share_border() {
        let at = placed(200.0, 0.0);
        let plain = Fake {
            ours: true,
            other: false,
            active: true,
            overlay: false,
        };
        assert_eq!(
            edge_hit(201.0, 300.0, at, false, Some(&plain)),
            EdgeHit::Miss
        );
        assert_eq!(edge_hit(201.0, 300.0, at, false, None), EdgeHit::Miss);
        let shared = Fake {
            overlay: true,
            ..plain
        };
        assert_eq!(
            edge_hit(201.0, 300.0, at, false, Some(&shared)),
            EdgeHit::ThroughOverlay
        );
        assert_eq!(
            edge_hit(203.0, 300.0, at, false, Some(&shared)),
            EdgeHit::Miss
        );
        let held = placed(200.0, 3.0);
        assert_eq!(
            edge_hit(201.0, 300.0, held, false, Some(&plain)),
            EdgeHit::Over
        );
        assert_eq!(
            edge_hit(180.0, 300.0, held, false, Some(&shared)),
            EdgeHit::ThroughOverlay
        );
    }

    #[test]
    fn crossing_the_screen_edge_is_noted_once_and_a_quick_return_comes_back() {
        let mut crossing = ScreenEdgeCrossing::default();
        assert_eq!(crossing.track(-10.0, 0.0), None);
        assert_eq!(crossing.track(1.0, 0.1), Some(ScreenEdge::Crossed));
        assert_eq!(crossing.track(5.0, 0.2), None);
        assert!(crossing.awaiting_return(0.7));
        assert_eq!(crossing.track(-2.0, 0.5), Some(ScreenEdge::Returned));
        assert_eq!(crossing.track(1.0, 1.0), Some(ScreenEdge::Crossed));
        assert_eq!(crossing.track(-2.0, 1.8), None);
        let mut far = ScreenEdgeCrossing::default();
        far.track(-1.0, 0.0);
        assert_eq!(far.track(200.0, 0.1), Some(ScreenEdge::Crossed));
        assert_eq!(far.track(-1.0, 0.2), None);
    }

    #[test]
    fn the_screen_edge_counts_only_for_a_window_against_it() {
        let frame = placed(10.0, 3.0).frame;
        assert!(sidebar_side_at_screen_edge(frame, SCREEN, false));
        assert!(!sidebar_side_at_screen_edge(
            placed(30.0, 3.0).frame,
            SCREEN,
            false
        ));
        assert!(!sidebar_side_at_screen_edge(
            placed(-5.0, 3.0).frame,
            SCREEN,
            false
        ));
        assert_eq!(past_screen_edge(-0.5, SCREEN, false), 1.0);
        assert_eq!(past_screen_edge(0.4, SCREEN, false), 0.0);
        assert_eq!(past_screen_edge(1512.2, SCREEN, true), 1.0);
    }

    #[test]
    fn points_go_to_the_ui_from_the_window_top_left() {
        let frame = placed(200.0, 3.0).frame;
        assert_eq!(root_point(190.0, 700.0, frame), [-10.0, 100.0]);
    }

    #[test]
    fn hidden_windows_never_need_a_global_pointer_monitor() {
        assert!(!window_needs_global(true, false, true, 240.0, true));
        assert!(!window_needs_global(false, true, false, 0.0, false));
        assert!(window_needs_global(true, true, false, 0.0, false));
        assert!(window_needs_global(false, true, true, 0.0, false));
        assert!(window_needs_global(false, true, false, 240.0, false));
        assert!(window_needs_global(false, true, false, 0.0, true));
    }
}
