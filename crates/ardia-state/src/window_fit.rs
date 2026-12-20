#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

impl Rect {
    pub fn overlap(self, other: Rect) -> f64 {
        let w = (self.x + self.w).min(other.x + other.w) - self.x.max(other.x);
        let h = (self.y + self.h).min(other.y + other.h) - self.y.max(other.y);
        if w > 0.0 && h > 0.0 { w * h } else { 0.0 }
    }

    pub fn holds(self, inner: Rect) -> bool {
        inner.x >= self.x
            && inner.y >= self.y
            && inner.x + inner.w <= self.x + self.w
            && inner.y + inner.h <= self.y + self.h
    }

    pub fn usable(self) -> bool {
        self.x.is_finite()
            && self.y.is_finite()
            && self.w.is_finite()
            && self.h.is_finite()
            && self.w > 0.0
            && self.h > 0.0
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Display {
    pub bounds: Rect,
    pub visible: Rect,
}

fn centred(start: f64, extent: f64, side: f64) -> f64 {
    (start + (extent - side) / 2.0)
        .round()
        .clamp(start, (start + extent - side).max(start))
}

fn kept(origin: f64, start: f64, extent: f64, side: f64) -> f64 {
    origin.clamp(start, (start + extent - side).max(start))
}

pub fn on_screen(frame: Rect, screens: &[Rect], target: usize, visible: Rect) -> Rect {
    placed(
        frame,
        holds_most(frame, screens.iter().copied(), target),
        visible,
    )
}

fn holds_most(frame: Rect, screens: impl Iterator<Item = Rect> + Clone, target: usize) -> bool {
    let mine = screens
        .clone()
        .nth(target)
        .map_or(0.0, |screen| frame.overlap(screen));
    mine > 0.0
        && screens
            .enumerate()
            .all(|(index, screen)| index == target || frame.overlap(screen) <= mine)
}

fn placed(frame: Rect, keep: bool, visible: Rect) -> Rect {
    let w = frame.w.min(visible.w);
    let h = frame.h.min(visible.h);
    if keep {
        Rect {
            x: kept(frame.x, visible.x, visible.w, w),
            y: kept(frame.y, visible.y, visible.h, h),
            w,
            h,
        }
    } else {
        Rect {
            x: centred(visible.x, visible.w, w),
            y: centred(visible.y, visible.h, h),
            w,
            h,
        }
    }
}

pub fn display_for(frame: Rect, displays: &[Display], primary: Option<usize>) -> Option<usize> {
    let usable = |index: &usize| displays[*index].visible.usable();
    let mut best: Option<(usize, f64)> = None;
    for index in (0..displays.len()).filter(usable) {
        let overlap = frame.overlap(displays[index].bounds);
        if overlap > 0.0 && best.is_none_or(|(_, most)| overlap > most) {
            best = Some((index, overlap));
        }
    }
    best.map(|(index, _)| index)
        .or_else(|| {
            primary
                .filter(|index| *index < displays.len())
                .filter(usable)
        })
        .or_else(|| (0..displays.len()).find(usable))
}

pub fn fit_on_displays(
    frame: Rect,
    displays: &[Display],
    primary: Option<usize>,
) -> Option<(usize, Rect)> {
    if !frame.usable() {
        return None;
    }
    let target = display_for(frame, displays, primary)?;
    let screens = displays.iter().map(|display| display.bounds);
    let keep = holds_most(frame, screens, target);
    Some((target, placed(frame, keep, displays[target].visible)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(x: f64, y: f64, w: f64, h: f64) -> Rect {
        Rect { x, y, w, h }
    }

    fn display(bounds: Rect, menu: f64) -> Display {
        Display {
            bounds,
            visible: rect(bounds.x, bounds.y + menu, bounds.w, bounds.h - menu),
        }
    }

    #[test]
    fn a_window_saved_on_a_monitor_that_is_gone_opens_centred_on_the_primary() {
        let laptop = display(rect(0.0, 0.0, 1512.0, 982.0), 33.0);
        let saved = rect(2000.0, 200.0, 1200.0, 800.0);
        assert_eq!(
            fit_on_displays(saved, &[laptop], Some(0)),
            Some((0, rect(156.0, 108.0, 1200.0, 800.0)))
        );
    }

    #[test]
    fn a_window_mostly_on_the_second_monitor_stays_there_inside_its_visible_area() {
        let left = display(rect(0.0, 0.0, 1512.0, 982.0), 33.0);
        let right = display(rect(1512.0, 0.0, 2560.0, 1440.0), 25.0);
        let saved = rect(1400.0, 900.0, 1200.0, 800.0);
        assert_eq!(
            fit_on_displays(saved, &[left, right], Some(0)),
            Some((1, rect(1512.0, 640.0, 1200.0, 800.0)))
        );
    }

    #[test]
    fn a_window_larger_than_every_monitor_shrinks_to_the_visible_area() {
        let only = display(rect(0.0, 0.0, 800.0, 600.0), 40.0);
        let saved = rect(-50.0, -50.0, 4000.0, 3000.0);
        assert_eq!(
            fit_on_displays(saved, &[only], None),
            Some((0, rect(0.0, 40.0, 800.0, 560.0)))
        );
    }

    #[test]
    fn displays_with_no_usable_area_are_never_chosen() {
        let broken = Display {
            bounds: rect(0.0, 0.0, 800.0, 600.0),
            visible: rect(0.0, 0.0, f64::NAN, 600.0),
        };
        let good = display(rect(800.0, 0.0, 800.0, 600.0), 0.0);
        assert_eq!(
            fit_on_displays(rect(10.0, 10.0, 300.0, 200.0), &[broken, good], Some(0)).map(|f| f.0),
            Some(1)
        );
        assert_eq!(
            fit_on_displays(rect(10.0, 10.0, 300.0, 200.0), &[broken], Some(0)),
            None
        );
        assert_eq!(
            fit_on_displays(rect(f64::NAN, 10.0, 300.0, 200.0), &[good], Some(0)),
            None
        );
        assert_eq!(
            fit_on_displays(rect(0.0, 0.0, 1.0, 1.0), &[], Some(0)),
            None
        );
    }

    #[test]
    fn a_fractional_screen_never_lets_a_centred_window_spill_out() {
        let visible = rect(0.1, 0.1, 0.7, 0.7);
        let gone = rect(50.0, 50.0, 5.0, 5.0);
        let placed = on_screen(gone, &[visible], 0, visible);
        assert!(visible.holds(placed), "{placed:?}");
    }

    #[test]
    fn every_saved_frame_on_every_monitor_layout_lands_inside_a_connected_visible_area() {
        let steps = [-3.0, -1.0, 0.0, 1.0, 2.0, 4.0, 7.0];
        let sizes = [1.0, 2.0, 3.0, 5.0, 9.0];
        let layouts: Vec<Vec<Display>> = vec![
            vec![display(rect(0.0, 0.0, 6.0, 5.0), 1.0)],
            vec![
                display(rect(0.0, 0.0, 6.0, 5.0), 1.0),
                display(rect(6.0, 0.0, 4.0, 7.0), 0.0),
            ],
            vec![
                display(rect(0.0, 0.0, 6.0, 5.0), 0.0),
                display(rect(-5.0, -2.0, 5.0, 3.0), 1.0),
            ],
        ];
        let mut checked = 0usize;
        for layout in &layouts {
            for connected in 1..=layout.len() {
                let displays = &layout[..connected];
                for primary in [None, Some(0), Some(connected)] {
                    for x in steps {
                        for y in steps {
                            for w in sizes {
                                for h in sizes {
                                    let saved = rect(x, y, w, h);
                                    let (index, placed) = fit_on_displays(saved, displays, primary)
                                        .expect("a connected display");
                                    let visible = displays[index].visible;
                                    assert!(visible.holds(placed), "{saved:?} -> {placed:?}");
                                    assert_eq!(placed.w, w.min(visible.w));
                                    assert_eq!(placed.h, h.min(visible.h));
                                    let fully_inside = visible.holds(saved);
                                    if fully_inside {
                                        assert_eq!(placed, saved);
                                    }
                                    checked += 1;
                                }
                            }
                        }
                    }
                }
            }
        }
        assert!(checked > 10_000);
    }
}
