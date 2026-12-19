//! The system's fonts, for text a document's own can't set (the editor's form values, text boxes
//! and typed signatures in Japanese, Greek, Arabic and the rest).

use std::sync::Arc;

/// A font file's bytes and the index of a face in it (a collection's, `.ttc`).
pub type Face = (Arc<dyn AsRef<[u8]> + Send + Sync>, u32);

/// A regular face of the system's fonts that has `c`, looked for among the fallback fonts of its
/// script (`script`, an ISO 15924 tag: `Arab`, `Grek`, `Hani`), `lang` (BCP 47: `ja`) choosing
/// among a script's; none without the `system-fonts` feature or when no font has it.
pub fn covering(c: char, script: [u8; 4], lang: Option<&str>) -> Option<Face> {
    #[cfg(feature = "system-fonts")]
    {
        crate::hayro::system_fonts::covering(c, script, lang)
    }
    #[cfg(not(feature = "system-fonts"))]
    {
        let _ = (c, script, lang);
        None
    }
}

/// The face of the system's family `family` (its letters and digits compared, case aside: a
/// PDF's "TimesNewRoman" finds Times New Roman) nearest that weight and slant; none without the
/// `system-fonts` feature or when the system has no such family.
pub fn family(family: &str, bold: bool, italic: bool) -> Option<Face> {
    #[cfg(feature = "system-fonts")]
    {
        crate::hayro::system_fonts::named(family, bold, italic)
    }
    #[cfg(not(feature = "system-fonts"))]
    {
        let _ = (family, bold, italic);
        None
    }
}
