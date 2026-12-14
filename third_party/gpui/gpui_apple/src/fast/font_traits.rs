// Modified by Longbridge for gpui-fast.
//! Fonts whose traits CoreText can't read.
//!
//! font-kit reads a font's weight, width, slant and symbolic traits as
//! numbers and panics when one isn't. Upstream skips such a font when it
//! loads a family. On some Macs that is every font of the families on disk
//! (Menlo, Helvetica, Arial, each face of each) while the system UI font
//! reads fine, so a family of them loaded as no fonts, and text asking for
//! one had nothing to draw with.
//!
//! Such a font is now kept (upstream still logs it), its traits taken as
//! regular wherever they're read: it draws as itself, and the family's faces
//! can't be told apart by weight or style.

use font_kit::{font::Font, properties::Properties};

pub(crate) fn properties(font: &Font) -> Properties {
    crate::text_system::properties_from_traits(&font.native_font().all_traits()).unwrap_or_default()
}
