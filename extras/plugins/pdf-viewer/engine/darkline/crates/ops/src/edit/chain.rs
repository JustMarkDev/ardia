//! The font chain: where an edit of page text sets a character its run's own font program can't
//! draw (a subset holds only the glyphs its text used: 771 of the 918 embedded fonts in our
//! corpus are subsets). After the run's own font and the document's other subsets of its face
//! (`faces`), in this order:
//!
//! 1. the system's copy of the same face, only when its advances match the PDF's widths (the same
//!    version of the font: edited text then measures and looks as the rest does);
//! 2. a bundled font drawn to that face's widths (Liberation for Arial, Helvetica, Times and
//!    Courier; Carlito for Calibri; Caladea for Cambria), so lines keep their length;
//! 3. a bundled font of the face's kind (sans, serif or mono) in its weight and slant;
//! 4. the system's font for a script none of these has (`scripts`: Japanese, Arabic, ...).
//!
//! Whatever sets a character is embedded as a subset of just the glyphs used, and the edit says
//! which font set which characters ([`Fallback`]); nothing the run had changes font.
//!
//! The bundled fonts (`crates/ops/fonts`, their licences beside them, all SIL OFL 1.1) are
//! Liberation 2.1.5 (Sans, Serif, Mono), Carlito and Caladea, each face cut to Latin, Greek,
//! Cyrillic, punctuation and common symbols and stored zlib-compressed (1.48 MB for the twenty
//! faces), inflated on first use. Made with fontTools:
//! `pyftsubset F --unicodes=U+20-7E,U+A0-24F,U+250-2FF,U+300-36F,U+370-3FF,U+400-52F,U+1E00-1EFF,U+2000-206F,U+20A0-20CF,U+2100-214F,U+2190-22FF,U+25A0-25FF,U+FB00-FB06 --layout-features='*' --name-IDs=0,1,2,3,4,5,6,13,14 --no-hinting --notdef-outline --no-glyph-names --drop-tables+=FFTM,DSIG`,
//! then `zlib.compress(level=9)`. No hinting: it cost 1 MB more (2.5 MB), and the renderer hints
//! only up to 32 pixels to the em, which phone and Retina text is past at its reading size.
//!
//! The browser build doesn't carry them: in app_bg.wasm they were 1.56 MB that no compression
//! shrinks, 17.7% of its download. Its page has them beside it, the app fetches them after its
//! first page is up and hands them over ([`add_bundled`]), and until all of them are in the chain
//! offers none ([`bundled_ready`]).

use std::io::Read;
use std::sync::{Arc, OnceLock};

/// What a fallback face is to the run's font.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    /// The system's copy of the run's own face, its advances the PDF's widths.
    Same,
    /// A bundled font drawn to the face's widths.
    LookAlike,
    /// A bundled font of the face's kind, weight and slant.
    Standin,
    /// The system's font for the character's script.
    Script,
}

/// Characters an edit set in a font other than its run's, and which.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
pub struct Fallback {
    /// The font's family name ("Liberation Sans").
    pub font: String,
    pub kind: Kind,
    pub chars: Vec<char>,
}

/// A face's data: a font file's bytes and the face's index in them.
pub(crate) type Data = Arc<dyn AsRef<[u8]> + Send + Sync>;

/// A face the chain offers.
#[derive(Clone)]
pub(crate) struct Candidate {
    pub data: Data,
    pub index: u32,
    pub kind: Kind,
}

/// A run's font's kind, weight and slant (from its descriptor's flags and its name).
#[derive(Clone, Copy, Debug)]
pub(crate) struct Style {
    pub mono: bool,
    pub serif: bool,
    pub bold: bool,
    pub italic: bool,
}

const FAMILIES: [&str; 5] = ["Liberation Sans", "Liberation Serif", "Liberation Mono", "Carlito", "Caladea"];
const SANS: usize = 0;
const SERIF: usize = 1;
const MONO: usize = 2;
const CALADEA: usize = 4;

macro_rules! faces {
    ($($f:literal),*) => {
        /// The bundled faces' files in `crates/ops/fonts`, by family (`FAMILIES`) and style.
        pub const BUNDLED_FILES: [[&str; 4]; 5] = [$([
            concat!($f, "-Regular.ttf.z"),
            concat!($f, "-Bold.ttf.z"),
            concat!($f, "-Italic.ttf.z"),
            concat!($f, "-BoldItalic.ttf.z"),
        ]),*];
        #[cfg(not(target_arch = "wasm32"))]
        static PACKED: [[&[u8]; 4]; 5] = [$([
            include_bytes!(concat!("../../fonts/", $f, "-Regular.ttf.z")).as_slice(),
            include_bytes!(concat!("../../fonts/", $f, "-Bold.ttf.z")).as_slice(),
            include_bytes!(concat!("../../fonts/", $f, "-Italic.ttf.z")).as_slice(),
            include_bytes!(concat!("../../fonts/", $f, "-BoldItalic.ttf.z")).as_slice(),
        ]),*];
    };
}

faces!("LiberationSans", "LiberationSerif", "LiberationMono", "Carlito", "Caladea");
static OPEN: [[OnceLock<Data>; 4]; 5] = [const { [const { OnceLock::new() }; 4] }; 5];

/// The browser's bundled faces as they arrived, still compressed, and how many have.
#[cfg(target_arch = "wasm32")]
static ARRIVED: [[OnceLock<Vec<u8>>; 4]; 5] = [const { [const { OnceLock::new() }; 4] }; 5];
#[cfg(target_arch = "wasm32")]
static COUNT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// A bundled face's file as fetched (`file`: one of [`BUNDLED_FILES`]): true once every one is in.
#[cfg(target_arch = "wasm32")]
pub fn add_bundled(file: &str, packed: Vec<u8>) -> bool {
    let at = BUNDLED_FILES.iter().enumerate().find_map(|(family, files)| Some((family, files.iter().position(|f| *f == file)?)));
    if let Some((family, style)) = at
        && ARRIVED[family][style].set(packed).is_ok()
    {
        COUNT.fetch_add(1, std::sync::atomic::Ordering::AcqRel);
    }
    bundled_ready()
}

/// Whether the chain has its bundled faces: always, but in the browser only once all of them have
/// arrived. All or none, so that an edit never sets text in the kind's stand-in for want of the
/// look-alike still on its way.
pub fn bundled_ready() -> bool {
    #[cfg(target_arch = "wasm32")]
    {
        COUNT.load(std::sync::atomic::Ordering::Acquire) == FAMILIES.len() * 4
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        true
    }
}

/// A bundled face's compressed bytes, if the chain has them.
fn packed(family: usize, style: usize) -> Option<&'static [u8]> {
    #[cfg(target_arch = "wasm32")]
    {
        bundled_ready().then(|| ARRIVED[family][style].get().map(Vec::as_slice)).flatten()
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        Some(PACKED[family][style])
    }
}

/// A bundled face, inflated once.
fn bundled(family: usize, bold: bool, italic: bool) -> Option<Data> {
    let style = bold as usize + 2 * italic as usize;
    let packed = packed(family, style)?;
    let data = OPEN[family][style].get_or_init(|| {
        let mut out = Vec::new();
        // Our own bytes: inflating them can't fail.
        let _ = flate2::read::ZlibDecoder::new(packed).read_to_end(&mut out);
        Arc::new(out)
    });
    Some(data.clone())
}

/// The bundled book serif family's files in `crates/ops/fonts` (`Caladea`: Regular, Bold, Italic,
/// BoldItalic). Reused by reading mode so Serif works in the browser and on desktops lacking any
/// of the system serif faces, without carrying a second copy of a serif font.
pub const SERIF_FILES: [&str; 4] = BUNDLED_FILES[CALADEA];

/// Inflates one bundled face if its compressed bytes are present (without waiting for all twenty
/// edit faces, so reading mode can register each serif face as soon as it arrives in the browser).
fn bundled_one(family: usize, style: usize) -> Option<Data> {
    #[cfg(target_arch = "wasm32")]
    let packed = ARRIVED[family][style].get().map(Vec::as_slice)?;
    #[cfg(not(target_arch = "wasm32"))]
    let packed = PACKED[family][style];
    let data = OPEN[family][style].get_or_init(|| {
        let mut out = Vec::new();
        // Our own bytes: inflating them can't fail.
        let _ = flate2::read::ZlibDecoder::new(packed).read_to_end(&mut out);
        Arc::new(out)
    });
    Some(data.clone())
}

/// Inflated TTF bytes for each style of the bundled serif family (`Caladea`: Regular, Bold,
/// Italic, BoldItalic) currently available: all four at once on native, and each face as soon as
/// `add_bundled` delivers it in the browser.
pub fn bundled_serif_faces() -> [Option<Arc<[u8]>>; 4] {
    std::array::from_fn(|style| {
        let data = bundled_one(CALADEA, style)?;
        Some(Arc::from((*data).as_ref()))
    })
}

/// The chain's own bold sans (Liberation Sans Bold), for words drawn where the system has no font
/// to give: a stamp's, in the browser's build, which has no system fonts at all. None there until
/// the bundled faces have arrived ([`bundled_ready`]).
pub(crate) fn sans_bold() -> Option<Data> {
    bundled(SANS, true, false)
}

/// A bundled face's family name (none for any other face).
fn bundled_name(data: &Data) -> Option<&'static str> {
    let p = (**data).as_ref().as_ptr();
    OPEN.iter().position(|styles| styles.iter().any(|s| s.get().is_some_and(|d| std::ptr::eq((**d).as_ref().as_ptr(), p)))).map(|i| FAMILIES[i])
}

/// A font name's letters and digits, lower case.
fn key(s: &str) -> String {
    s.chars().filter(char::is_ascii_alphanumeric).flat_map(char::to_lowercase).collect()
}

/// The family a PDF font's name gives (its subset tag already off): the PostScript name's part
/// before its style ("Arial-BoldMT", "TimesNewRomanPS-ItalicMT", "Calibri,Bold"), less a maker's
/// "MT", "PS" or "PSMT", or a style run on without a hyphen ("ArialBold").
pub(crate) fn family_of(name: &str) -> String {
    let joined = !name.contains(['-', ',']);
    let mut s = name.split(['-', ',']).next().unwrap_or(name).to_string();
    for suffix in ["PSMT", "MT", "PS"] {
        if s.len() > suffix.len() && s.ends_with(suffix) {
            s.truncate(s.len() - suffix.len());
            break;
        }
    }
    if joined {
        for style in ["BoldItalic", "BoldOblique", "Bold", "Italic", "Oblique", "Regular"] {
            if s.len() > style.len() && s.ends_with(style) {
                s.truncate(s.len() - style.len());
                break;
            }
        }
    }
    s
}

/// The bundled family drawn to `family`'s widths, if there is one: metric-compatible families
/// only (a font that just looks alike, FreeSerif for Times, would move every line's end).
fn look_alike(family: &str) -> Option<usize> {
    let k = key(family);
    let is = |names: &[&str]| names.contains(&k.as_str());
    if is(&["arial", "helvetica", "arimo", "liberationsans", "nimbussans", "nimbussansl", "texgyreheros", "freesans"]) {
        Some(SANS)
    } else if is(&["times", "timesnewroman", "timesroman", "tinos", "liberationserif", "nimbusroman", "nimbusromno9l", "texgyretermes"]) {
        Some(SERIF)
    } else if is(&["courier", "couriernew", "cousine", "liberationmono", "nimbusmono", "nimbusmonol", "texgyrecursor", "freemono"]) {
        Some(MONO)
    } else if is(&["calibri", "carlito"]) {
        Some(3)
    } else if is(&["cambria", "caladea"]) {
        Some(4)
    } else {
        None
    }
}

/// Whether a face may be embedded: its OS/2 `fsType` neither restricts it nor allows bitmaps only.
pub(crate) fn embeddable(data: &Data, index: u32) -> bool {
    use skrifa::raw::TableProvider;
    let Ok(f) = skrifa::FontRef::from_index((**data).as_ref(), index) else { return false };
    let fs = f.os2().map(|o| o.fs_type()).unwrap_or(0);
    !(fs & 0x000f == 0x0002 || fs & 0x0200 != 0)
}

/// Whether a face's advances are a PDF font's widths (`widths`: each character the font draws and
/// its width, thousandths of an em): within a unit for at least 98% of the characters both have,
/// three at the least (fewer can't tell one version from another).
fn same_widths(data: &Data, index: u32, widths: &[(char, f64)]) -> bool {
    use skrifa::MetadataProvider;
    use skrifa::raw::TableProvider;
    let Ok(f) = skrifa::FontRef::from_index((**data).as_ref(), index) else { return false };
    let Ok(head) = f.head() else { return false };
    let k = 1000.0 / head.units_per_em().max(16) as f64;
    let (cmap, gm) = (f.charmap(), f.glyph_metrics(skrifa::instance::Size::unscaled(), skrifa::instance::LocationRef::default()));
    let (mut n, mut ok) = (0usize, 0usize);
    for (c, w) in widths {
        let Some(adv) = cmap.map(*c).and_then(|g| gm.advance_width(g)) else { continue };
        n += 1;
        ok += ((adv as f64 * k - w).abs() <= 1.0) as usize;
    }
    n >= 3 && ok * 50 >= n * 49
}

/// The faces after a run's own and its siblings, in the chain's order (see the module's notes;
/// the script fallback is the setter's, last). `name`: the run's font's name, its tag off.
pub(crate) fn candidates(name: &str, style: Style, widths: &[(char, f64)]) -> Vec<Candidate> {
    let family = family_of(name);
    let mut out = Vec::new();
    if let Some((data, index)) = reader_core::fonts::family(&family, style.bold, style.italic)
        && embeddable(&data, index)
        && same_widths(&data, index, widths)
    {
        out.push(Candidate { data, index, kind: Kind::Same });
    }
    let alike = look_alike(&family);
    if let Some(data) = alike.and_then(|f| bundled(f, style.bold, style.italic)) {
        out.push(Candidate { data, index: 0, kind: Kind::LookAlike });
    }
    let kind = if style.mono { MONO } else if style.serif { SERIF } else { SANS };
    if alike != Some(kind)
        && let Some(data) = bundled(kind, style.bold, style.italic)
    {
        out.push(Candidate { data, index: 0, kind: Kind::Standin });
    }
    out
}

/// A face's family name: a bundled one's, else its name table's.
pub(crate) fn family_name(data: &Data, index: u32) -> String {
    use skrifa::MetadataProvider;
    if let Some(n) = bundled_name(data) {
        return n.to_string();
    }
    skrifa::FontRef::from_index((**data).as_ref(), index)
        .ok()
        .and_then(|f| f.localized_strings(skrifa::string::StringId::FAMILY_NAME).english_or_first().map(|s| s.to_string()))
        .unwrap_or_else(|| "a system font".into())
}

/// Whether a face has a glyph for `c`.
pub(crate) fn has(data: &Data, index: u32, c: char) -> bool {
    use skrifa::MetadataProvider;
    skrifa::FontRef::from_index((**data).as_ref(), index).is_ok_and(|f| f.charmap().map(c).is_some())
}
