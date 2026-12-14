//! The width and advance of an `em` in fonts that have no `m`.
//!
//! [`TextSystem::em_width`] and [`TextSystem::em_advance`] measure the font's
//! own `m` glyph, and upstream fails when there is none. Fonts without Latin
//! letters — Hebrew, Arabic, CJK, symbol and emoji fonts — are valid and
//! common as an element's font, so `em` and `ch`-style measurements of their
//! text failed. For those fonts the `m` is measured where text in them would
//! get it: in the font platform shaping falls back to. Fonts that have an `m`
//! are measured exactly as upstream measures them.

use anyhow::Result;

use crate::{FontId, FontRun, GlyphId, Pixels, TextSystem};

/// [`TextSystem::em_width`]: the width of the font's `m`, or of the `m`
/// platform shaping falls back to when the font has none.
pub(crate) fn em_width(
    text_system: &TextSystem,
    font_id: FontId,
    font_size: Pixels,
) -> Result<Pixels> {
    let (id, glyph) = resolve_m(text_system, font_id, font_size)?;
    let width = text_system
        .platform_text_system
        .typographic_bounds(id, glyph)?
        .size
        .width;
    Ok(scale_m(text_system, font_id, id, font_size, width))
}

/// [`TextSystem::em_advance`]: the advance of the font's `m`, or of the `m`
/// platform shaping falls back to when the font has none.
pub(crate) fn em_advance(
    text_system: &TextSystem,
    font_id: FontId,
    font_size: Pixels,
) -> Result<Pixels> {
    let (id, glyph) = resolve_m(text_system, font_id, font_size)?;
    let advance = text_system.platform_text_system.advance(id, glyph)?.width;
    Ok(scale_m(text_system, font_id, id, font_size, advance))
}

fn scale_m(
    text_system: &TextSystem,
    requested: FontId,
    actual: FontId,
    size: Pixels,
    width: f32,
) -> Pixels {
    let units = text_system.units_per_em(actual) as f32;
    if requested == actual {
        size * (width / units)
    } else {
        size * width / units
    }
}

fn resolve_m(
    text_system: &TextSystem,
    font_id: FontId,
    font_size: Pixels,
) -> Result<(FontId, GlyphId)> {
    let platform = &text_system.platform_text_system;
    if let Some(glyph) = platform.glyph_for_char(font_id, 'm') {
        return Ok((font_id, glyph));
    }
    let layout = platform.layout_line("m", font_size, &[FontRun { len: 1, font_id }]);
    layout
        .runs
        .iter()
        .filter(|run| run.font_id != font_id)
        .find_map(|run| Some((run.font_id, run.glyphs.first()?.id)))
        .ok_or_else(|| anyhow::anyhow!("glyph not found for character 'm'"))
}
