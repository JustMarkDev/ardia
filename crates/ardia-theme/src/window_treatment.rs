use crate::color::RgbaColor;
use crate::profile_theme::WindowTreatment;

impl WindowTreatment {
    pub fn page_background(&self) -> RgbaColor {
        let base = if self.dark {
            RgbaColor::rgb8(36, 36, 36)
        } else {
            RgbaColor::WHITE
        };
        self.content_fill
            .over(self.composite(0.5, 0.5, base))
            .opaque()
    }
}
