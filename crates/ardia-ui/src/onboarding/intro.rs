pub const ICON: f32 = 96.0;
pub const INSET: f32 = 28.0;
pub const ICON_FROM: f32 = 0.6;
pub const LETTER_RISE: f32 = 14.0;
pub const TAGLINE_RISE: f32 = 6.0;
pub const EXIT_SCALE_RISE: f32 = 0.08;
pub const EXIT_HOLD: f32 = 0.6;
pub const WORDMARK: &str = "Ardia";
pub const TAGLINE: &str = "Your new home on the internet";
pub const LETTER: f32 = 0.52;
pub const TAGLINE_IN: f32 = 0.6;
pub const EXIT: f32 = 0.65;
pub const ICON_AT: f32 = 0.25;
pub const LETTERS_AT: f32 = 1.15;
pub const LETTER_STEP: f32 = 0.055;
pub const SKIP_MS: f32 = ardia_theme::motion::duration::ms(ardia_theme::motion::duration::SLOW);

pub fn tagline_at() -> f32 {
    LETTERS_AT + (WORDMARK.len() as f32 - 1.0) * LETTER_STEP + LETTER + 0.15
}

pub fn exit_at() -> f32 {
    tagline_at() + TAGLINE_IN + 1.1
}

pub fn end() -> f32 {
    exit_at() + EXIT
}
