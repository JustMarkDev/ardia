use super::TypeSize;
use crate::dev_tokens::{TokenSlot, f32_or, value};

pub const DISPLAY_POINTS: f32 = 22.0;
pub const HERO_POINTS: f32 = 26.0;

pub fn display_points() -> f32 {
    f32_or(TokenSlot::TypeDisplay, DISPLAY_POINTS)
}

pub fn hero_points() -> f32 {
    f32_or(TokenSlot::TypeHero, HERO_POINTS)
}

impl TypeSize {
    pub const fn dev_slot(self) -> TokenSlot {
        match self {
            TypeSize::Badge => TokenSlot::TypeBadge,
            TypeSize::Tiny => TokenSlot::TypeTiny,
            TypeSize::Caption => TokenSlot::TypeCaption,
            TypeSize::Small => TokenSlot::TypeSmall,
            TypeSize::Body => TokenSlot::TypeBody,
            TypeSize::Title => TokenSlot::TypeTitle,
            TypeSize::Large => TokenSlot::TypeLarge,
        }
    }

    pub(crate) fn scaled_points(self) -> Option<f32> {
        value(self.dev_slot())
            .or_else(|| crate::theme_look::themed_points(self))
            .filter(|points| (points - self.base_points()).abs() > f32::EPSILON)
    }
}
