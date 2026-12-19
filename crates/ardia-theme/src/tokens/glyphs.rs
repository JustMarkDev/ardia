pub mod icon_size {
    pub const XXS: f32 = 8.0;
    pub const XS: f32 = 9.0;
    pub const S: f32 = 10.0;
    pub const M: f32 = 11.0;
    pub const L: f32 = 12.0;
    pub const XL: f32 = 13.0;
    pub const ALL: [(&str, f32); 6] = [
        ("XXS", XXS),
        ("XS", XS),
        ("S", S),
        ("M", M),
        ("L", L),
        ("XL", XL),
    ];
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct IconButtonSize {
    pub box_size: f32,
    pub glyph: f32,
}

pub mod icon_button {
    use super::{IconButtonSize, icon_size};
    use crate::tokens::{capsule, concentric, radius};

    pub fn nested_radius(outer: f32, inset: f32, side: f32) -> f32 {
        let minimum = outer.min(radius::control()) / 2.0;
        concentric(outer, inset).max(minimum).min(capsule(side))
    }

    pub const XS: IconButtonSize = IconButtonSize {
        box_size: 20.0,
        glyph: icon_size::XS,
    };
    pub const S: IconButtonSize = IconButtonSize {
        box_size: 22.0,
        glyph: icon_size::S,
    };
    pub const M: IconButtonSize = IconButtonSize {
        box_size: 24.0,
        glyph: icon_size::M,
    };
    pub const L: IconButtonSize = IconButtonSize {
        box_size: 26.0,
        glyph: icon_size::L,
    };
    pub const TOOLBAR: IconButtonSize = IconButtonSize {
        box_size: 30.0,
        glyph: 15.0,
    };
}
