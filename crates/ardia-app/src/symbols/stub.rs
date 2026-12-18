use ardia_ui::icon_picker::symbols::SymbolRequest;
use ardia_ui::primitives::symbol_glyphs::{SymbolMask, SymbolRaster};

pub(super) fn render(_request: &SymbolRequest<'_>) -> Option<Vec<u8>> {
    None
}

pub(super) fn mask(_raster: &SymbolRaster<'_>, _fit: f32) -> Option<SymbolMask> {
    None
}
