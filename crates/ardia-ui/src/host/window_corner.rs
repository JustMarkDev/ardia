#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WindowCorner {
    pub current: f32,
    pub windowed: f32,
}

impl WindowCorner {
    pub const fn same(radius: f32) -> Self {
        WindowCorner {
            current: radius,
            windowed: radius,
        }
    }
}
