use ardia_platform::LogicalRect;

pub(crate) fn client_pixels(frame: LogicalRect, scale: f64) -> [i32; 4] {
    frame.to_array().map(|value| (value * scale).round() as i32)
}

pub(crate) struct WindowBorderOffset {
    pub width: i32,
    pub height: i32,
}

impl WindowBorderOffset {
    pub fn window_pixels(&self, [x, y, width, height]: [i32; 4]) -> [i32; 4] {
        [
            x - self.width / 2,
            y - self.height / 2,
            width + self.width,
            height + self.height,
        ]
    }

    pub fn logical(&self, [x, y, width, height]: [i32; 4], scale: f64) -> LogicalRect {
        LogicalRect::new(
            f64::from(x + self.width / 2) / scale,
            f64::from(y + self.height / 2) / scale,
            f64::from(width - self.width) / scale,
            f64::from(height - self.height) / scale,
        )
    }
}
