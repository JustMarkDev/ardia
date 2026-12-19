use crate::CMapResolverFn;
use crate::FontLoader;
use crate::GlyphId;
use crate::generated::glyph_names;
use crate::program::{FontProgram, ProgramKind};
use crate::standard_font::select_standard_font;
use crate::{
    FallbackFontQuery, FontFlags, FontQuery, read_to_unicode, stretch_factor, strip_subset_prefix,
};
use hayro_cmap::{BfString, CMap, CharacterCollection, CidFamily, WritingMode};
use hayro_syntax::object;
use hayro_syntax::object::Dict;
use hayro_syntax::object::Name;
use hayro_syntax::object::Stream;
use hayro_syntax::object::dict::keys::*;
use hayro_syntax::object::{Array, Object};
use kurbo::{Affine, Vec2};
use rustc_hash::FxHashMap;
use std::cell::OnceCell;
use std::collections::BTreeMap;
use std::ops::Deref;
use std::sync::Arc;

#[derive(Debug)]
pub(crate) struct Type0Font {
    program: FontProgram,
    horizontal: bool,
    dw: f32,
    dw2: (f32, f32),
    widths: CidValues<f32>,
    encoding: CMap,
    to_unicode: Option<CMap>,
    widths2: CidValues<[f32; 3]>,
    cid_to_gid_map: CidToGIdMap,
    /// PostScript name from the PDF.
    postscript_name: Option<String>,
    /// Font flags from the font descriptor.
    font_flags: Option<FontFlags>,
    /// Whether this font is using a fallback (non-embedded) font.
    fallback: bool,
    /// Whether the `to_unicode` map is a UCS2 `CMap` (CID-indexed) rather than
    /// a `ToUnicode` `CMap` (code-indexed).
    to_unicode_is_cid_indexed: bool,
    /// An embedded font's glyphs' characters, from its own Unicode `cmap`, read the first time
    /// one is asked for without a ToUnicode map.
    glyph_chars: OnceCell<FxHashMap<GlyphId, char>>,
    /// A substitute's vertical forms (`FontProgram::vertical_substitutes`), read the first time
    /// a vertical CMap's code asks for one.
    vertical_substitutes: OnceCell<FxHashMap<GlyphId, GlyphId>>,
    /// The encoding is a Unicode CMap (`UniJIS-UCS2-H`, `UniGB-UTF16-H`, ...): each code is its
    /// character, in UCS-2 or UTF-16.
    unicode_encoding: bool,
}

impl Type0Font {
    pub(crate) fn new(dict: &Dict<'_>, loader: &FontLoader<'_>) -> Option<Self> {
        let cmap_resolver = loader.cmap_resolver;
        let cmap = read_encoding(&dict.get::<Object<'_>>(ENCODING)?, cmap_resolver)?;

        let horizontal = cmap.metadata().writing_mode != Some(WritingMode::Vertical);
        let unicode_encoding = cmap.metadata().name.as_deref().is_some_and(|n| {
            n.starts_with(b"Uni") && (n.windows(4).any(|w| w == b"UCS2") || n.windows(5).any(|w| w == b"UTF16"))
        });

        let descendant_font = dict
            .get::<Array<'_>>(DESCENDANT_FONTS)?
            .iter::<Dict<'_>>()
            .next()?;
        let font_descriptor = descendant_font
            .get::<Dict<'_>>(FONT_DESC)
            .unwrap_or_default();

        let character_collection = cmap
            .metadata()
            .character_collection
            .clone()
            .filter(|cc| cc.family != CidFamily::AdobeIdentity)
            .or_else(|| read_cid_system_info(&descendant_font));

        let (program, fallback, _is_standard_fallback) =
            match load_program(&font_descriptor, loader) {
                Some(program) => (program, false, false),
                None => {
                    let (query, is_standard) =
                        if let Some((standard, _)) = select_standard_font(dict, &font_descriptor) {
                            (FontQuery::Standard(standard), true)
                        } else {
                            let mut query = FallbackFontQuery::new(dict);
                            query.character_collection = character_collection.clone();

                            (FontQuery::Fallback(query), false)
                        };

                    (loader.programs.resolve(&query)?, true, is_standard)
                }
            };

        let default_width = descendant_font.get::<f32>(DW).unwrap_or(1000.0);
        let dw2 = descendant_font
            .get::<[f32; 2]>(DW2)
            .map(|v| (v[0], v[1]))
            .unwrap_or((880.0, -1000.0));

        let widths = descendant_font
            .get::<Array<'_>>(W)
            .and_then(|a| read_widths(&a))
            .unwrap_or_default();
        let widths2 = descendant_font
            .get::<Array<'_>>(W2)
            .and_then(|a| read_widths2(&a))
            .unwrap_or_default();
        let needs_inverse = program.kind() == ProgramKind::Cff && program.is_cid_keyed();
        let cid_to_gid_map = CidToGIdMap::new(&descendant_font, needs_inverse).unwrap_or_default();
        let mut to_unicode = read_to_unicode(dict, cmap_resolver);
        let mut to_unicode_is_cid_indexed = false;

        // If there is no ToUnicode map, try to get the UCS2 CMap.
        // Patched: for an embedded font too, whose text is otherwise lost (an Adobe-Japan1
        // TrueType subset without a `cmap` table, Identity-V: pdf.js's vertical.pdf); a
        // substitute's glyphs are still the only ones found through it (`map_code`).
        if to_unicode.is_none()
            && let Some(cc) = character_collection.as_ref()
            && let Some(ucs2_name) = cc.family.ucs2_cmap()
            && let Some(data) = (cmap_resolver)(ucs2_name)
        {
            let resolver = cmap_resolver.clone();
            if let Some(ucs2_cmap) = CMap::parse(data, move |n| (resolver)(n)) {
                to_unicode = Some(ucs2_cmap);
                to_unicode_is_cid_indexed = true;
            }
        }

        let postscript_name = dict
            .get::<Name<'_>>(BASE_FONT)
            .map(|n| strip_subset_prefix(n.as_str()).to_string());

        // Extract font flags from descriptor
        let font_flags = font_descriptor
            .get::<u32>(FLAGS)
            .and_then(FontFlags::from_bits);

        Some(Self {
            horizontal,
            encoding: cmap,
            to_unicode,
            program,
            dw: default_width,
            dw2,
            widths,
            widths2,
            cid_to_gid_map,
            postscript_name,
            font_flags,
            fallback,
            to_unicode_is_cid_indexed,
            unicode_encoding,
            glyph_chars: OnceCell::new(),
            vertical_substitutes: OnceCell::new(),
        })

    }

    pub(crate) fn map_code(&self, code: u32) -> GlyphId {
        // A Unicode encoding's code is its character: the substitute's glyph for it, even for a
        // character the collection has no CID for.
        if self.fallback
            && let Some(glyph) = self.code_char(code).and_then(|c| self.char_glyph(c))
        {
            return glyph;
        }

        let Some(cid) = self.code_to_cid(code) else {
            return GlyphId::NOTDEF;
        };

        // UCS2 maps are indexed by CIDs, while embededd `ToUnicode` maps are
        // indexed by character code.
        let to_unicode_key = if self.to_unicode_is_cid_indexed {
            cid
        } else {
            code
        };

        if self.fallback
            && let Some(glyph) = self.map_via_unicode(to_unicode_key)
        {
            // Yay, Unicode worked!
            return glyph;
        }

        // At this point, not much we can do anymore. Just hope that the
        // selected font has the right glyph order, and map via that.

        match self.program.kind() {
            ProgramKind::Sfnt => self.cid_to_gid_map.map(cid as u16),
            ProgramKind::Cff => {
                if self.program.is_cid_keyed() {
                    // Very confusing stuff going on here, see https://github.com/mozilla/pdf.js/pull/15563.
                    // The PDF spec makes it sounds like cid-to-gid map should only be used for TrueType fonts,
                    // but Acrobat also seems to support it for CFF fonts with some weird behavior.
                    if matches!(self.cid_to_gid_map, CidToGIdMap::Identity) {
                        self.program.glyph_by_cid(cid).unwrap_or(GlyphId::NOTDEF)
                    } else {
                        GlyphId::new(self.cid_to_gid_map.inverse_map(GlyphId::new(cid)) as u32)
                    }
                } else {
                    self.cid_to_gid_map.map(cid as u16)
                }
            }
            // Maybe we need similar processing to CFF fonts? But since
            // Type1 fonts are invalid anyway, let's just ignore for now.
            ProgramKind::Type1 => GlyphId::new(cid),
        }
    }

    /// Map a character code (or CID) to a glyph ID
    /// by first getting its Unicode and then looking up the codepoint in the
    /// font's cmap.
    fn map_via_unicode(&self, key: u32) -> Option<GlyphId> {
        let to_unicode = self.to_unicode.as_ref()?;

        let character = to_unicode
            .lookup_bf_string(key)
            .or_else(|| {
                for len in 0..4 {
                    if let Some(code) = to_unicode.lookup_cid_code(key, len)
                        && let Some(code) = char::from_u32(code)
                    {
                        return Some(BfString::Char(code));
                    }
                }

                None
            })
            .and_then(|bf| match bf {
                BfString::Char(c) => Some(c),
                BfString::String(_) => None,
            })?;

        self.char_glyph(character)
    }

    /// The glyph for a character: through the font's cmap, or its glyph names via the AGL.
    /// Patched: in a vertical CMap, its vertical form, as other readers set a substitute (a
    /// Japanese column's ー and 〜 were drawn across it): the font's `vert`/`vrt2` glyph, else
    /// its Unicode vertical presentation form's; else the character's own (`turn`).
    fn char_glyph(&self, character: char) -> Option<GlyphId> {
        let glyph = self.horizontal_glyph(character)?;
        if self.horizontal || !self.fallback {
            return Some(glyph);
        }
        let substitutes = self
            .vertical_substitutes
            .get_or_init(|| self.program.vertical_substitutes());
        if let Some(vertical) = substitutes.get(&glyph) {
            return Some(*vertical);
        }
        Some(
            vertical_form(character)
                .and_then(|form| self.horizontal_glyph(form))
                .unwrap_or(glyph),
        )
    }

    /// Patched: how to draw `glyph`, set for `code` in a vertical CMap, turned a quarter
    /// clockwise about the middle of its em box: a character vertical text turns (UAX #50's
    /// `Tr`: ー, 〜, brackets) drawn in its horizontal form, for want of a vertical one in the
    /// substitute, as Poppler and pdf.js do.
    pub(crate) fn turn(&self, glyph: GlyphId, code: u32) -> Option<Affine> {
        if self.horizontal || !self.fallback || glyph == GlyphId::NOTDEF {
            return None;
        }
        let Some(BfString::Char(c)) = self.char_code_to_unicode(code) else {
            return None;
        };
        if !turned(c) || self.horizontal_glyph(c) != Some(glyph) {
            return None;
        }
        // The em box vertical text sets the glyph in (`origin_displacement`): its width wide,
        // from DW2's origin (880 above the baseline) down its advance (1000).
        let cid = self.code_to_cid(code).unwrap_or(0);
        let width = f64::from(self.program.advance_width(glyph).unwrap_or(1000.0));
        let (top, advance) = match self.widths2.get(cid) {
            Some([w1, _, v]) => (f64::from(v), f64::from(w1)),
            None => (f64::from(self.dw2.0), f64::from(self.dw2.1)),
        };
        let centre = Vec2::new(width / 2.0, top + advance / 2.0);
        Some(
            Affine::translate(centre)
                * Affine::rotate(-std::f64::consts::FRAC_PI_2)
                * Affine::translate(-centre),
        )
    }

    /// A character's glyph through the font's cmap or glyph names, as set horizontally.
    fn horizontal_glyph(&self, character: char) -> Option<GlyphId> {
        match self.program.kind() {
            ProgramKind::Sfnt => self.program.cmap_glyph(character),
            ProgramKind::Cff | ProgramKind::Type1 => glyph_names::get_reverse(character)
                .and_then(|name| self.program.glyph_by_name(name)),
        }
    }

    /// The character an embedded font's own Unicode `cmap` maps to `glyph`: of a glyph
    /// several map to, the first not in a compatibility block (Kangxi radicals, compatibility
    /// ideographs, which a CJK font maps to its unified ideographs' glyphs); never a
    /// private-use one, which says nothing.
    fn glyph_char(&self, glyph: GlyphId) -> Option<char> {
        if glyph == GlyphId::NOTDEF {
            return None;
        }
        let chars = self.glyph_chars.get_or_init(|| {
            let compatibility = |c: char| {
                matches!(c as u32, 0x2E80..=0x2FDF | 0xF900..=0xFAFF | 0x2F800..=0x2FA1F)
            };
            let mut chars = FxHashMap::default();
            for (c, glyph) in self.program.unicode_mappings() {
                if matches!(c as u32, 0xE000..=0xF8FF | 0xF0000..) {
                    continue;
                }
                chars
                    .entry(glyph)
                    .and_modify(|had: &mut char| {
                        if compatibility(*had) && !compatibility(c) {
                            *had = c;
                        }
                    })
                    .or_insert(c);
            }
            chars
        });
        chars.get(&glyph).copied()
    }

    /// The character a code stands for in a Unicode encoding: UCS-2, or UTF-16 with a
    /// surrogate pair in a four-byte code.
    fn code_char(&self, code: u32) -> Option<char> {
        if !self.unicode_encoding {
            return None;
        }
        if code > 0xFFFF {
            let (high, low) = (code >> 16, code & 0xFFFF);
            if !(0xD800..0xDC00).contains(&high) || !(0xDC00..0xE000).contains(&low) {
                return None;
            }
            return char::from_u32(0x10000 + ((high - 0xD800) << 10) + (low - 0xDC00));
        }
        char::from_u32(code)
    }

    fn code_to_cid(&self, code: u32) -> Option<u32> {
        for byte_len in 1..=4_u8 {
            if let Some(cid) = self.encoding.lookup_cid_code(code, byte_len) {
                return Some(cid);
            }
        }

        None
    }

    pub(crate) fn program(&self) -> FontProgram {
        self.program.clone()
    }

    pub(crate) fn glyph_stretch(&self, glyph: GlyphId, code: u32) -> f64 {
        if self.fallback
            && let Some(cid) = self.code_to_cid(code)
            && let Some(actual_width) = self.program.advance_width(glyph)
            // Only use an expected width if there is an explicit /W array,
            // not the default width, as it leads to weird results from my testing.
            && let Some(expected_width) = self.widths.get(cid)
        {
            return stretch_factor(expected_width, actual_width);
        }

        1.0
    }

    pub(crate) fn font_data(&self) -> Option<crate::FontData> {
        match self.program.kind() {
            ProgramKind::Sfnt | ProgramKind::Cff => Some(self.program.data().clone()),
            ProgramKind::Type1 => None,
        }
    }

    /// Get the PostScript name.
    pub(crate) fn postscript_name(&self) -> Option<&str> {
        self.postscript_name.as_deref()
    }

    /// Get the font weight (100-900, 400=normal, 700=bold).
    ///
    /// Returns `None` if weight cannot be determined (CFF fonts or invalid weight).
    pub(crate) fn weight(&self) -> Option<u32> {
        self.program.weight()
    }

    /// Check if font is italic based on font flags or font attributes.
    pub(crate) fn is_italic(&self) -> bool {
        if let Some(flags) = &self.font_flags
            && flags.contains(FontFlags::ITALIC)
        {
            return true;
        }
        self.program.is_italic()
    }

    /// Check if font is serif based on font flags.
    pub(crate) fn is_serif(&self) -> bool {
        self.font_flags
            .as_ref()
            .is_some_and(|f| f.contains(FontFlags::SERIF))
    }

    /// Check if font is monospace based on font flags or font metrics.
    pub(crate) fn is_monospace(&self) -> bool {
        if let Some(flags) = &self.font_flags
            && flags.contains(FontFlags::FIXED_PITCH)
        {
            return true;
        }
        self.program.is_monospace()
    }

    pub(crate) fn code_advance(&self, code: u32) -> Vec2 {
        let cid = self.code_to_cid(code).unwrap_or(0);
        if self.horizontal {
            Vec2::new(self.horizontal_width(cid) as f64, 0.0)
        } else if let Some([w, _, _]) = self.widths2.get(cid) {
            Vec2::new(0.0, w as f64)
        } else {
            Vec2::new(0.0, self.dw2.1 as f64)
        }
    }

    fn horizontal_width(&self, cid: u32) -> f32 {
        self.widths.get(cid).unwrap_or(self.dw)
    }

    pub(crate) fn is_horizontal(&self) -> bool {
        self.horizontal
    }

    pub(crate) fn read_code(&self, bytes: &[u8], offset: usize) -> (u32, usize) {
        let mut code = 0_u32;
        let remaining = bytes.len() - offset;

        for n in 0..4.min(remaining) {
            code = (code << 8) | bytes[offset + n] as u32;

            if self.encoding.lookup_cid_code(code, (n + 1) as u8).is_some() {
                return (code, n + 1);
            }
        }

        // No CID for any length: the code is as long as the codespace range it falls in (PDF
        // 9.7.6.2), so the codes after it stay in step.
        if let Some(n) = codespace_len(&self.encoding, &bytes[offset..]) {
            let code = bytes[offset..offset + n].iter().fold(0, |c, b| (c << 8) | u32::from(*b));
            return (code, n);
        }

        (0, 1)
    }

    pub(crate) fn origin_displacement(&self, code: u32) -> Vec2 {
        let cid = self.code_to_cid(code).unwrap_or(0);

        if self.is_horizontal() {
            Vec2::default()
        } else if let Some([_, v1, v2]) = self.widths2.get(cid) {
            Vec2::new(-v1 as f64, -v2 as f64)
        } else {
            Vec2::new(-self.horizontal_width(cid) as f64 / 2.0, -self.dw2.0 as f64)
        }
    }

    pub(crate) fn char_code_to_unicode(&self, code: u32) -> Option<BfString> {
        // The document's own ToUnicode map comes first; without it, a Unicode encoding's code
        // is its character.
        if !self.to_unicode_is_cid_indexed
            && let Some(to_unicode) = &self.to_unicode
        {
            return to_unicode.lookup_bf_string(code);
        }
        if let Some(c) = self.code_char(code) {
            return Some(BfString::Char(c));
        }
        // Patched: an embedded font's glyph read back through its own `cmap`, which names the
        // glyph the code draws even where the font's CIDs aren't its collection's (Poppler and
        // pdf.js read it too); the collection's UCS2 CMap only for a glyph it doesn't map.
        if !self.fallback
            && self.program.kind() == ProgramKind::Sfnt
            && let Some(c) = self.glyph_char(self.map_code(code))
        {
            return Some(BfString::Char(c));
        }
        if let Some(to_unicode) = &self.to_unicode {
            let key = if self.to_unicode_is_cid_indexed {
                self.code_to_cid(code).unwrap_or(0)
            } else {
                code
            };
            return to_unicode.lookup_bf_string(key);
        }

        None
    }
}

#[derive(Debug, Default)]
enum CidToGIdMap {
    #[default]
    Identity,
    Mapped {
        forward: Vec<u16>,
        inverse: FxHashMap<GlyphId, u16>,
    },
}

impl CidToGIdMap {
    fn new(dict: &Dict<'_>, with_inverse: bool) -> Option<Self> {
        if let Some(name) = dict.get::<Name<'_>>(CID_TO_GID_MAP) {
            if name.deref() == IDENTITY {
                Some(Self::Identity)
            } else {
                None
            }
        } else if let Some(stream) = dict.get::<Stream<'_>>(CID_TO_GID_MAP) {
            let decoded = stream.decoded_data().ok()?;
            let forward: Vec<u16> = decoded
                .as_chunks::<2>()
                .0
                .iter()
                .take(usize::from(u16::MAX) + 1)
                .map(|gid| u16::from_be_bytes(*gid))
                .collect();

            let mut inverse = FxHashMap::default();
            if with_inverse {
                inverse.reserve(forward.len());
                for (cid, gid) in forward.iter().enumerate() {
                    inverse.insert(GlyphId::new(u32::from(*gid)), cid as u16);
                }
            }

            Some(Self::Mapped { forward, inverse })
        } else {
            None
        }
    }

    fn map(&self, code: u16) -> GlyphId {
        match self {
            Self::Identity => GlyphId::new(code as u32),
            Self::Mapped { forward, .. } => forward
                .get(usize::from(code))
                .map_or(GlyphId::NOTDEF, |gid| GlyphId::new(u32::from(*gid))),
        }
    }

    fn inverse_map(&self, gid: GlyphId) -> u16 {
        match self {
            Self::Identity => gid.to_u32() as u16,
            Self::Mapped { inverse, .. } => {
                inverse.get(&gid).copied().unwrap_or(gid.to_u32() as u16)
            }
        }
    }
}

fn load_program(descriptor: &Dict<'_>, loader: &FontLoader<'_>) -> Option<FontProgram> {
    // PDF has a distinction between CIDFontType0 and CIDFontType 2, with
    // specific requirements what font type can appear where. However, some
    // PDFs use wrong metadata, so we simply bruteforce without even looking
    // at the metadata.
    let stream = descriptor
        .get::<Stream<'_>>(FONT_FILE2)
        .or_else(|| descriptor.get::<Stream<'_>>(FONT_FILE3))
        // See PDFBOX-2599. Apparently, Acrobat accepts this as well.
        .or_else(|| descriptor.get::<Stream<'_>>(FONT_FILE))?;

    loader.programs.load(&stream)
}

/// Patched: a CID font's widths (/W, /W2) by CID. Read as runs (each one value or a list of them,
/// a later run overriding an earlier one where they overlap, as inserting each CID into a map
/// did), then a map of the CIDs if they're at most 65536 (every real font's; a lookup a glyph, as
/// upstream), else left as runs: a range over 45 million CIDs (a damaged file, found by fuzzing)
/// was 896 MB and 1.5 s as a map.
#[derive(Debug)]
enum CidValues<T> {
    Map(FxHashMap<u32, T>),
    Runs(Runs<T>),
}

impl<T> Default for CidValues<T> {
    fn default() -> Self {
        Self::Map(FxHashMap::default())
    }
}

impl<T: Copy> CidValues<T> {
    fn get(&self, cid: u32) -> Option<T> {
        match self {
            Self::Map(map) => map.get(&cid).copied(),
            Self::Runs(runs) => runs.get(cid),
        }
    }
}

#[derive(Debug, Default)]
struct Runs<T> {
    /// Each run by its first CID: its last, and its values.
    runs: BTreeMap<u32, (u32, RunValues<T>)>,
}

#[derive(Debug, Clone)]
enum RunValues<T> {
    One(T),
    /// The values from the index on, the first the run's first CID's.
    List(Arc<[T]>, usize),
}

impl<T: Copy> Runs<T> {
    fn get(&self, cid: u32) -> Option<T> {
        let (&first, (last, values)) = self.runs.range(..=cid).next_back()?;
        if cid > *last {
            return None;
        }
        match values {
            RunValues::One(v) => Some(*v),
            RunValues::List(list, at) => list.get(at + (cid - first) as usize).copied(),
        }
    }

    /// `values` for `first` to `last`, cutting what overlaps it out of the runs there.
    fn set(&mut self, first: u32, last: u32, values: RunValues<T>) {
        let overlapping: Vec<u32> = self
            .runs
            .range(..=last)
            .rev()
            .take_while(|(_, (end, _))| *end >= first)
            .map(|(&start, _)| start)
            .collect();
        for start in overlapping {
            let (end, old) = self.runs.remove(&start).unwrap();
            if start < first {
                self.runs.insert(start, (first - 1, old.clone()));
            }
            if end > last {
                let rest = match old {
                    RunValues::One(v) => RunValues::One(v),
                    RunValues::List(list, at) => {
                        RunValues::List(list, at + (last + 1 - start) as usize)
                    }
                };
                self.runs.insert(last + 1, (end, rest));
            }
        }
        self.runs.insert(first, (last, values));
    }

    fn into_values(self) -> CidValues<T> {
        let cids: u64 = self
            .runs
            .iter()
            .map(|(&first, &(last, _))| u64::from(last - first) + 1)
            .sum();
        if cids > 1 << 16 {
            return CidValues::Runs(self);
        }
        let mut map = FxHashMap::default();
        for (first, (last, values)) in self.runs {
            for cid in first..=last {
                let value = match &values {
                    RunValues::One(v) => *v,
                    RunValues::List(list, at) => list[at + (cid - first) as usize],
                };
                map.insert(cid, value);
            }
        }
        CidValues::Map(map)
    }

    /// A list's values from `first` on. As inserting each CID did, a list past `u32::MAX`
    /// spoils the whole array (`None`).
    fn set_list(&mut self, first: u32, list: Vec<T>) -> Option<()> {
        first.checked_add(u32::try_from(list.len()).ok()?)?;
        if !list.is_empty() {
            let last = first + (list.len() - 1) as u32;
            self.set(first, last, RunValues::List(list.into(), 0));
        }
        Some(())
    }
}

fn read_widths(arr: &Array<'_>) -> Option<CidValues<f32>> {
    let mut runs = Runs::default();
    let mut iter = arr.flex_iter();

    loop {
        if let Some((first, range)) = iter.next::<(u32, Array<'_>)>() {
            runs.set_list(first, range.iter::<f32>().collect())?;
        } else if let Some((first, second, width)) = iter.next::<(u32, u32, f32)>() {
            if first <= second {
                runs.set(first, second, RunValues::One(width));
            }
        } else {
            break;
        }
    }

    Some(runs.into_values())
}

fn read_widths2(arr: &Array<'_>) -> Option<CidValues<[f32; 3]>> {
    let mut runs = Runs::default();
    let mut iter = arr.flex_iter();

    loop {
        if let Some((first, range)) = iter.next::<(u32, Array<'_>)>() {
            let mut iter = range.iter::<f32>();
            let mut list = Vec::new();

            while let Some(w) = iter.next() {
                let v1 = iter.next()?;
                let v2 = iter.next()?;
                list.push([w, v1, v2]);
            }
            runs.set_list(first, list)?;
        } else if let Some((first, second, w, v1, v2)) = iter.next::<(u32, u32, f32, f32, f32)>() {
            if first <= second {
                runs.set(first, second, RunValues::One([w, v1, v2]));
            }
        } else {
            break;
        }
    }

    Some(runs.into_values())
}

fn read_cid_system_info(descendant_font: &Dict<'_>) -> Option<CharacterCollection> {
    let info = descendant_font.get::<Dict<'_>>(CIDSYSTEMINFO)?;
    let registry = info.get::<object::String<'_>>(REGISTRY)?;
    let ordering = info.get::<object::String<'_>>(ORDERING)?;
    let supplement = info.get::<i32>(SUPPLEMENT).unwrap_or(0);
    let family = CidFamily::from_registry_ordering(registry.deref(), ordering.deref());

    Some(CharacterCollection { family, supplement })
}

fn read_encoding(object: &Object<'_>, cmap_resolver: &CMapResolverFn) -> Option<CMap> {
    // TODO: Support fetching CMaps referenced via `usecmap` in the PDF.
    match object {
        Object::Name(n) => {
            let cmap_type = hayro_cmap::CMapName::from_bytes(n.deref());
            match cmap_type {
                hayro_cmap::CMapName::IdentityH => Some(CMap::identity_h()),
                hayro_cmap::CMapName::IdentityV => Some(CMap::identity_v()),
                _ => {
                    let data = (cmap_resolver)(cmap_type)?;
                    let resolver = cmap_resolver.clone();
                    CMap::parse(data, move |n| (resolver)(n))
                }
            }
        }
        Object::Stream(s) => {
            let decoded = s.decoded_data().ok()?;
            let resolver = cmap_resolver.clone();
            CMap::parse(&decoded, move |n| (resolver)(n))
        }
        _ => None,
    }
}

/// The length of the code at the start of `bytes` by the CMap's codespace ranges (its own, else
/// those of the CMap it uses).
fn codespace_len(cmap: &CMap, bytes: &[u8]) -> Option<usize> {
    let mut cur = Some(cmap);
    while let Some(m) = cur {
        let ranges = m.codespace_ranges();
        if !ranges.is_empty() {
            let mut code = 0_u32;
            for (n, b) in bytes.iter().take(4).enumerate() {
                code = (code << 8) | u32::from(*b);
                if ranges.iter().any(|r| {
                    usize::from(r.byte_len()) == n + 1 && (r.low()..=r.high()).contains(&code)
                }) {
                    return Some(n + 1);
                }
            }
            return None;
        }
        cur = m.base();
    }
    None
}

/// Patched: the Unicode vertical presentation form of a CJK punctuation mark (their
/// compatibility decompositions read backwards, a fullwidth mark for its ASCII one), for a
/// substitute with no `vert` feature.
fn vertical_form(c: char) -> Option<char> {
    Some(match c {
        '\u{FF0C}' => '\u{FE10}',
        '\u{3001}' => '\u{FE11}',
        '\u{3002}' => '\u{FE12}',
        '\u{FF1A}' => '\u{FE13}',
        '\u{FF1B}' => '\u{FE14}',
        '\u{FF01}' => '\u{FE15}',
        '\u{FF1F}' => '\u{FE16}',
        '\u{3016}' => '\u{FE17}',
        '\u{3017}' => '\u{FE18}',
        '\u{2026}' => '\u{FE19}',
        '\u{2025}' => '\u{FE30}',
        '\u{2014}' => '\u{FE31}',
        '\u{2013}' => '\u{FE32}',
        '\u{FF3F}' => '\u{FE33}',
        '\u{FF08}' => '\u{FE35}',
        '\u{FF09}' => '\u{FE36}',
        '\u{FF5B}' => '\u{FE37}',
        '\u{FF5D}' => '\u{FE38}',
        '\u{3014}' => '\u{FE39}',
        '\u{3015}' => '\u{FE3A}',
        '\u{3010}' => '\u{FE3B}',
        '\u{3011}' => '\u{FE3C}',
        '\u{300A}' => '\u{FE3D}',
        '\u{300B}' => '\u{FE3E}',
        '\u{3008}' => '\u{FE3F}',
        '\u{3009}' => '\u{FE40}',
        '\u{300C}' => '\u{FE41}',
        '\u{300D}' => '\u{FE42}',
        '\u{300E}' => '\u{FE43}',
        '\u{300F}' => '\u{FE44}',
        '\u{FF3B}' => '\u{FE47}',
        '\u{FF3D}' => '\u{FE48}',
        _ => return None,
    })
}

/// Patched: CJK characters vertical text turns a quarter clockwise (UAX #50's `Tr`), when the
/// font has no vertical form of them: the long vowel mark, wave dashes, brackets.
fn turned(c: char) -> bool {
    matches!(
        c,
        '\u{3008}'..='\u{3011}'
            | '\u{3014}'..='\u{301C}'
            | '\u{30A0}'
            | '\u{30FC}'
            | '\u{FF08}'
            | '\u{FF09}'
            | '\u{FF3B}'
            | '\u{FF3D}'
            | '\u{FF5B}'..='\u{FF60}'
    )
}
