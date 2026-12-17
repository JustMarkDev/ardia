use crate::dev_tokens::{TokenSlot, f32_or};

pub const NONE: f32 = 0.0;
pub const XXS: f32 = 2.0;
pub const XS: f32 = 4.0;
pub const S: f32 = 6.0;
pub const M: f32 = 8.0;
pub const ML: f32 = 10.0;
pub const L: f32 = 12.0;
pub const XL: f32 = 16.0;
pub const XXL: f32 = 20.0;
pub const XXXL: f32 = 24.0;
pub const HUGE: f32 = 32.0;

pub const SCALE: [(f32, TokenSlot); 10] = [
    (XXS, TokenSlot::SpaceXxs),
    (XS, TokenSlot::SpaceXs),
    (S, TokenSlot::SpaceS),
    (M, TokenSlot::SpaceM),
    (ML, TokenSlot::SpaceMl),
    (L, TokenSlot::SpaceL),
    (XL, TokenSlot::SpaceXl),
    (XXL, TokenSlot::SpaceXxl),
    (XXXL, TokenSlot::SpaceXxxl),
    (HUGE, TokenSlot::SpaceHuge),
];

pub fn live(value: f32) -> f32 {
    SCALE
        .iter()
        .find(|(step, _)| *step == value)
        .map_or(value, |(step, slot)| f32_or(*slot, *step))
}

pub fn xxs() -> f32 {
    f32_or(TokenSlot::SpaceXxs, XXS)
}

pub fn xs() -> f32 {
    f32_or(TokenSlot::SpaceXs, XS)
}

pub fn s() -> f32 {
    f32_or(TokenSlot::SpaceS, S)
}

pub fn m() -> f32 {
    f32_or(TokenSlot::SpaceM, M)
}

pub fn ml() -> f32 {
    f32_or(TokenSlot::SpaceMl, ML)
}

pub fn l() -> f32 {
    f32_or(TokenSlot::SpaceL, L)
}

pub fn xl() -> f32 {
    f32_or(TokenSlot::SpaceXl, XL)
}

pub fn xxl() -> f32 {
    f32_or(TokenSlot::SpaceXxl, XXL)
}

pub fn xxxl() -> f32 {
    f32_or(TokenSlot::SpaceXxxl, XXXL)
}

pub fn huge() -> f32 {
    f32_or(TokenSlot::SpaceHuge, HUGE)
}
