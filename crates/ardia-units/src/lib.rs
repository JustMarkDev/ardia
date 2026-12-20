#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
#![forbid(unsafe_code)]
#![doc = include_str!("../README.md")]

macro_rules! unit {
    ($name:ident, $valid:expr) => {
        #[derive(Clone, Copy, Debug, PartialEq, PartialOrd)]
        #[repr(transparent)]
        pub struct $name(f32);

        impl $name {
            pub fn new(value: f32) -> Option<Self> {
                (value.is_finite() && ($valid)(value)).then_some(Self(value))
            }

            pub const fn get(self) -> f32 {
                self.0
            }
        }
    };
}

unit!(LogicalPx, |_| true);
unit!(PhysicalPx, |_| true);
unit!(ScreenPt, |_| true);
unit!(ScaleFactor, |value| value > 0.0);
unit!(TextScaleFactor, |value| value > 0.0);

impl LogicalPx {
    pub fn to_physical(self, scale: ScaleFactor) -> Option<PhysicalPx> {
        self.round_trip(scale).map(|(physical, _)| physical)
    }

    fn round_trip(self, scale: ScaleFactor) -> Option<(PhysicalPx, Self)> {
        let pixel = PhysicalPx::new(self.0 * scale.0)?;
        let restored = pixel.to_logical(scale)?;
        ((restored.0 - self.0).abs() <= 0.125).then_some((pixel, restored))
    }

    pub fn apply_text_scale(self, scale: TextScaleFactor) -> Option<Self> {
        Self::new(self.0 * scale.0)
    }
}

impl PhysicalPx {
    pub fn to_logical(self, scale: ScaleFactor) -> Option<LogicalPx> {
        LogicalPx::new(self.0 / scale.0)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect<U> {
    left: U,
    top: U,
    right: U,
    bottom: U,
}

pub type LogicalRect = Rect<LogicalPx>;
pub type PhysicalRect = Rect<PhysicalPx>;

impl<U: Copy + PartialOrd> Rect<U> {
    pub fn from_edges(left: U, top: U, right: U, bottom: U) -> Option<Self> {
        (left <= right && top <= bottom).then_some(Self {
            left,
            top,
            right,
            bottom,
        })
    }

    pub fn edges(self) -> [U; 4] {
        [self.left, self.top, self.right, self.bottom]
    }

    fn map<V: Copy + PartialOrd>(self, convert: impl Fn(U) -> Option<V>) -> Option<Rect<V>> {
        Rect::from_edges(
            convert(self.left)?,
            convert(self.top)?,
            convert(self.right)?,
            convert(self.bottom)?,
        )
    }
}

impl LogicalRect {
    pub fn to_physical(self, scale: ScaleFactor) -> Option<PhysicalRect> {
        self.map(|px| px.to_physical(scale))
    }

    pub fn clamp_to_work_area(self, area: Self) -> Self {
        let (left, right) = fit(self.left, self.right, area.left, area.right);
        let (top, bottom) = fit(self.top, self.bottom, area.top, area.bottom);
        Self {
            left,
            top,
            right,
            bottom,
        }
    }
}

impl PhysicalRect {
    pub fn to_logical(self, scale: ScaleFactor) -> Option<LogicalRect> {
        self.map(|px| px.to_logical(scale))
    }
}

fn fit(
    start: LogicalPx,
    end: LogicalPx,
    low: LogicalPx,
    high: LogicalPx,
) -> (LogicalPx, LogicalPx) {
    if start <= low && end >= high {
        (low, high)
    } else if start < low {
        let shifted = f64::from(low.0) + (f64::from(end.0) - f64::from(start.0));
        (low, LogicalPx(shifted.min(f64::from(high.0)) as f32))
    } else if end > high {
        let shifted = f64::from(high.0) - (f64::from(end.0) - f64::from(start.0));
        (LogicalPx(shifted.max(f64::from(low.0)) as f32), high)
    } else {
        (start, end)
    }
}

#[cfg(kani)]
mod proofs;

#[cfg(test)]
mod tests;
