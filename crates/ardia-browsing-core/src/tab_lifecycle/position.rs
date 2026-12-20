pub const POSITION_STEP: f64 = 1024.0;

#[must_use]
pub fn position_between(lower: Option<f64>, upper: Option<f64>) -> Option<f64> {
    match (lower, upper) {
        (None, None) => Some(0.0),
        (Some(lower), None) => Some(lower + POSITION_STEP),
        (None, Some(upper)) => Some(upper - POSITION_STEP),
        (Some(lower), Some(upper)) => {
            let middle = f64::midpoint(lower, upper);
            (middle > lower && middle < upper && upper - lower > 1e-6).then_some(middle)
        }
    }
}

#[must_use]
pub fn end_position(positions: impl DoubleEndedIterator<Item = f64>) -> f64 {
    positions.last().map_or(0.0, |last| last + POSITION_STEP)
}

#[cfg(kani)]
#[kani::proof]
fn position_between_stays_strictly_ordered() {
    let lower: f64 = kani::any();
    let upper: f64 = kani::any();
    kani::assume(lower.is_finite() && upper.is_finite());
    kani::assume(lower.abs() < 1e12 && upper.abs() < 1e12);
    if let Some(mid) = position_between(Some(lower), Some(upper)) {
        assert!(mid > lower && mid < upper);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn midpoint_respects_order_and_precision_floor() {
        assert_eq!(position_between(None, None), Some(0.0));
        assert_eq!(position_between(Some(0.0), None), Some(POSITION_STEP));
        assert_eq!(position_between(None, Some(0.0)), Some(-POSITION_STEP));
        assert_eq!(position_between(Some(0.0), Some(1024.0)), Some(512.0));
        assert_eq!(position_between(Some(1.0), Some(1.0 + 1e-7)), None);
        assert_eq!(position_between(Some(5.0), Some(5.0)), None);
        assert_eq!(position_between(Some(10.0), Some(5.0)), None);
    }
}
