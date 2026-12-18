#[cfg(feature = "svg")]
use crate::swap_rgba_pa_to_bgra;
use crate::{AssetSource, DevicePixels, IsZero, RenderImage, Result, SharedString, Size};
#[cfg(feature = "svg")]
use collections::HashMap;
#[cfg(feature = "svg")]
use image::Frame;
#[cfg(feature = "svg")]
use parking_lot::Mutex;
#[cfg(feature = "svg")]
use resvg::tiny_skia::Pixmap;
#[cfg(feature = "svg")]
use smallvec::SmallVec;
use std::sync::Arc;
#[cfg(feature = "svg")]
use std::{
    any::Any,
    path::Path,
    sync::{LazyLock, OnceLock},
};

#[cfg(feature = "svg")]
#[cfg(target_os = "macos")]
const EMOJI_FONT_FAMILIES: &[&str] = &["Apple Color Emoji", ".AppleColorEmojiUI"];

#[cfg(feature = "svg")]
#[cfg(target_os = "windows")]
const EMOJI_FONT_FAMILIES: &[&str] = &["Segoe UI Emoji", "Segoe UI Symbol"];

#[cfg(feature = "svg")]
#[cfg(any(target_os = "linux", target_os = "freebsd"))]
const EMOJI_FONT_FAMILIES: &[&str] = &[
    "Noto Color Emoji",
    "Emoji One",
    "Twitter Color Emoji",
    "JoyPixels",
];

#[cfg(feature = "svg")]
#[cfg(not(any(
    target_os = "macos",
    target_os = "windows",
    target_os = "linux",
    target_os = "freebsd",
)))]
const EMOJI_FONT_FAMILIES: &[&str] = &[];

#[doc(hidden)]
pub fn is_emoji_presentation(c: char) -> bool {
    matches!(
        c as u32,
        0x231A..=0x231B | 0x23E9..=0x23EC | 0x23F0 | 0x23F3 | 0x25FD..=0x25FE
        | 0x2614..=0x2615 | 0x2648..=0x2653 | 0x267F | 0x2693 | 0x26A1 | 0x26AA..=0x26AB
        | 0x26BD..=0x26BE | 0x26C4..=0x26C5 | 0x26CE | 0x26D4 | 0x26EA | 0x26F2..=0x26F3
        | 0x26F5 | 0x26FA | 0x26FD | 0x2705 | 0x270A..=0x270B | 0x2728 | 0x274C | 0x274E
        | 0x2753..=0x2755 | 0x2757 | 0x2795..=0x2797 | 0x27B0 | 0x27BF | 0x2B1B..=0x2B1C
        | 0x2B50 | 0x2B55 | 0x1F004 | 0x1F0CF | 0x1F18E | 0x1F191..=0x1F19A
        | 0x1F1E6..=0x1F1FF | 0x1F201 | 0x1F21A | 0x1F22F | 0x1F232..=0x1F236
        | 0x1F238..=0x1F23A | 0x1F250..=0x1F251 | 0x1F300..=0x1F320 | 0x1F32D..=0x1F335
        | 0x1F337..=0x1F37C | 0x1F37E..=0x1F393 | 0x1F3A0..=0x1F3CA | 0x1F3CF..=0x1F3D3
        | 0x1F3E0..=0x1F3F0 | 0x1F3F4 | 0x1F3F8..=0x1F43E | 0x1F440 | 0x1F442..=0x1F4FC
        | 0x1F4FF..=0x1F53D | 0x1F54B..=0x1F54E | 0x1F550..=0x1F567 | 0x1F57A
        | 0x1F595..=0x1F596 | 0x1F5A4 | 0x1F5FB..=0x1F64F | 0x1F680..=0x1F6C5 | 0x1F6CC
        | 0x1F6D0..=0x1F6D2 | 0x1F6D5..=0x1F6D7 | 0x1F6DC..=0x1F6DF | 0x1F6EB..=0x1F6EC
        | 0x1F6F4..=0x1F6FC | 0x1F7E0..=0x1F7EB | 0x1F7F0 | 0x1F90C..=0x1F93A
        | 0x1F93C..=0x1F945 | 0x1F947..=0x1F9FF | 0x1FA70..=0x1FA7C | 0x1FA80..=0x1FA89
        | 0x1FA8F..=0x1FAC6 | 0x1FACE..=0x1FADC | 0x1FADF..=0x1FAE9 | 0x1FAF0..=0x1FAF8
    )
}

#[cfg(feature = "svg")]
fn font_has_char(db: &usvg::fontdb::Database, id: usvg::fontdb::ID, ch: char) -> bool {
    db.with_face_data(id, |font_data, face_index| {
        ttf_parser::Face::parse(font_data, face_index)
            .ok()
            .and_then(|face| face.glyph_index(ch))
            .is_some()
    })
    .unwrap_or(false)
}

#[cfg(feature = "svg")]
fn select_emoji_font(
    ch: char,
    fonts: &[usvg::fontdb::ID],
    db: &usvg::fontdb::Database,
    families: &[&str],
) -> Option<usvg::fontdb::ID> {
    for family_name in families {
        let query = usvg::fontdb::Query {
            families: &[usvg::fontdb::Family::Name(family_name)],
            weight: usvg::fontdb::Weight(400),
            stretch: usvg::fontdb::Stretch::Normal,
            style: usvg::fontdb::Style::Normal,
        };

        let Some(id) = db.query(&query) else {
            continue;
        };

        if fonts.contains(&id) || !font_has_char(db, id, ch) {
            continue;
        }

        return Some(id);
    }

    None
}

/// When rendering SVGs, we render them at twice the size to get a higher-quality result.
pub const SMOOTH_SVG_SCALE_FACTOR: f32 = 2.;

#[derive(Clone, PartialEq, Hash, Eq)]
#[expect(missing_docs)]
pub struct RenderSvgParams {
    pub path: SharedString,
    pub size: Size<DevicePixels>,
}

#[derive(Clone)]
#[expect(missing_docs)]
pub struct SvgRenderer {
    asset_source: Arc<dyn AssetSource>,
    #[cfg(feature = "svg")]
    usvg_options: Arc<OnceLock<Box<dyn Any + Send + Sync>>>,
}

#[cfg(feature = "svg")]
#[expect(missing_docs)]
pub struct ParsedSvg(usvg::Tree);

#[cfg(feature = "svg")]
impl ParsedSvg {
    #[expect(missing_docs)]
    pub fn intrinsic_size(&self) -> Size<f32> {
        let dimensions = self.0.size();
        Size::new(dimensions.width(), dimensions.height())
    }
}

#[cfg(not(feature = "svg"))]
#[expect(missing_docs)]
pub struct ParsedSvg(());

/// The font of an SVG `<text>` element, as the values of its presentation attributes.
#[derive(Clone, Copy, Debug)]
pub struct SvgTextFont<'a> {
    /// The `font-family` list.
    pub family: &'a str,
    /// The `font-size`, in pixels.
    pub size: f32,
    /// The `font-weight`.
    pub weight: &'a str,
    /// The `font-style`.
    pub style: &'a str,
}

/// The size in which to rasterize the SVG.
#[derive(Clone, Copy)]
pub enum SvgSize {
    /// A width in device pixels. The SVG retains its aspect ratio.
    Size(Size<DevicePixels>),
    /// An exact width and height in device pixels.
    ExactSize(Size<DevicePixels>),
    /// A logical scaling factor to apply to the size provided by the SVG.
    ScaleFactor(f32),
}

impl From<f32> for SvgSize {
    fn from(scale_factor: f32) -> Self {
        Self::ScaleFactor(scale_factor)
    }
}

#[cfg(feature = "svg")]
#[cold]
#[inline(never)]
fn build_usvg_options(asset_source: Arc<dyn AssetSource>) -> usvg::Options<'static> {
    static SYSTEM_FONT_DB: LazyLock<Arc<usvg::fontdb::Database>> = LazyLock::new(|| {
        let mut db = usvg::fontdb::Database::new();
        db.load_system_fonts();
        Arc::new(db)
    });

    let enriched_fontdb = Arc::new(OnceLock::<Mutex<FontDatabase>>::new());

    let default_font_resolver = usvg::FontResolver::default_font_selector();
    let font_resolver = Box::new({
        let enriched_fontdb = enriched_fontdb.clone();
        move |font: &usvg::Font, db: &mut Arc<usvg::fontdb::Database>| {
            let fontdb = enriched_fontdb.get_or_init(|| {
                let mut db = (**SYSTEM_FONT_DB).clone();
                load_bundled_fonts(&*asset_source, &mut db);
                fix_generic_font_families(&mut db);
                Mutex::new(FontDatabase {
                    database: Arc::new(db),
                    owned_faces: HashMap::default(),
                    remaining_owned_bytes: MAX_OWNED_FONT_BYTES,
                    fallback_faces: HashMap::default(),
                })
            });
            if db.is_empty() {
                *db = fontdb.lock().database.clone();
            }
            let id = default_font_resolver(font, db).or_else(|| {
                let sans_query = usvg::fontdb::Query {
                    families: &[usvg::fontdb::Family::SansSerif],
                    ..Default::default()
                };
                db.query(&sans_query)
                    .or_else(|| db.faces().next().map(|f| f.id))
            })?;
            Some(fontdb.lock().owned_face(db, id))
        }
    });
    let default_fallback_selection = usvg::FontResolver::default_fallback_selector();
    let fallback_selection = Box::new(
        move |ch: char, fonts: &[usvg::fontdb::ID], db: &mut Arc<usvg::fontdb::Database>| {
            let mut select = |fonts: &[usvg::fontdb::ID]| {
                if is_emoji_presentation(ch) {
                    if let Some(id) = select_emoji_font(ch, fonts, db.as_ref(), EMOJI_FONT_FAMILIES)
                    {
                        return Some(id);
                    }
                }

                default_fallback_selection(ch, fonts, db)
            };
            let Some(fontdb) = enriched_fontdb.get() else {
                return select(fonts);
            };
            let face = cached_fallback_face(fontdb, ch, fonts, select)?;
            let owned_face = fontdb.lock().owned_face(db, face);
            Some(if fonts.contains(&owned_face) {
                face
            } else {
                owned_face
            })
        },
    );
    usvg::Options {
        resources_dir: None,
        dpi: 96.0,
        font_family: "Times New Roman".to_owned(),
        font_size: 12.0,
        languages: vec!["en".to_string()],
        shape_rendering: usvg::ShapeRendering::default(),
        text_rendering: usvg::TextRendering::default(),
        image_rendering: usvg::ImageRendering::default(),
        default_size: usvg::Size::from_wh(100.0, 100.0).unwrap(),
        image_href_resolver: usvg::ImageHrefResolver {
            resolve_data: Box::new(|_, _, _| None),
            resolve_string: Box::new(|_, _| None),
        },
        font_resolver: usvg::FontResolver {
            select_font: font_resolver,
            select_fallback: fallback_selection,
        },
        fontdb: Arc::new(usvg::fontdb::Database::new()),
        style_sheet: None,
        max_depth: usvg::DEFAULT_MAX_DEPTH,
    }
}

#[expect(missing_docs)]
impl SvgRenderer {
    pub fn new(asset_source: Arc<dyn AssetSource>) -> Self {
        Self {
            asset_source,
            #[cfg(feature = "svg")]
            usvg_options: Arc::new(OnceLock::new()),
        }
    }

    #[cfg(feature = "svg")]
    #[cold]
    #[inline(never)]
    fn usvg_options(&self) -> &usvg::Options<'static> {
        self.usvg_options
            .get_or_init(|| Box::new(build_usvg_options(self.asset_source.clone())))
            .downcast_ref::<usvg::Options<'static>>()
            .unwrap()
    }

    #[cfg(feature = "svg")]
    pub fn parse_svg(&self, bytes: &[u8]) -> Result<ParsedSvg, usvg::Error> {
        usvg::Tree::from_data(bytes, self.usvg_options()).map(ParsedSvg)
    }

    #[cfg(not(feature = "svg"))]
    pub fn parse_svg(&self, _bytes: &[u8]) -> Result<ParsedSvg, usvg::Error> {
        Err(usvg::Error::InvalidSize)
    }

    #[cfg(feature = "svg")]
    pub fn measure_text_width(
        &self,
        text: &str,
        font: &SvgTextFont<'_>,
    ) -> Result<f32, usvg::Error> {
        let mut svg = String::from(
            r#"<svg xmlns="http://www.w3.org/2000/svg"><text xml:space="preserve" text-decoration="underline" font-family=""#,
        );
        push_xml_escaped(&mut svg, font.family);
        svg.push_str(r#"" font-weight=""#);
        push_xml_escaped(&mut svg, font.weight);
        svg.push_str(r#"" font-style=""#);
        push_xml_escaped(&mut svg, font.style);
        let size = font.size;
        svg.push_str(&format!(r#"" font-size="{size}">"#));
        push_xml_escaped(&mut svg, text);
        svg.push_str("</text></svg>");

        let tree = usvg::Tree::from_str(&svg, self.usvg_options())?;
        Ok(underline_width(tree.root()))
    }

    #[cfg(not(feature = "svg"))]
    pub fn measure_text_width(
        &self,
        _text: &str,
        _font: &SvgTextFont<'_>,
    ) -> Result<f32, usvg::Error> {
        Err(usvg::Error::InvalidSize)
    }

    #[cfg(feature = "svg")]
    pub fn render_parsed(
        &self,
        svg: &ParsedSvg,
        size: impl Into<SvgSize>,
    ) -> Result<Arc<RenderImage>, usvg::Error> {
        let (size, image_scale_factor) = match size.into() {
            SvgSize::Size(size) => (SvgSize::Size(size), 1.0),
            SvgSize::ExactSize(size) => (SvgSize::ExactSize(size), 1.0),
            SvgSize::ScaleFactor(scale_factor) => (
                SvgSize::ScaleFactor(scale_factor * SMOOTH_SVG_SCALE_FACTOR),
                SMOOTH_SVG_SCALE_FACTOR,
            ),
        };
        let pixmap = rasterize_tree(&svg.0, size)?;
        let mut buffer =
            image::ImageBuffer::from_raw(pixmap.width(), pixmap.height(), pixmap.take()).unwrap();

        for pixel in buffer.chunks_exact_mut(4) {
            swap_rgba_pa_to_bgra(pixel);
        }

        let mut image = RenderImage::new(SmallVec::from_const([Frame::new(buffer)]));
        image.scale_factor = image_scale_factor;
        Ok(Arc::new(image))
    }

    #[cfg(not(feature = "svg"))]
    pub fn render_parsed(
        &self,
        _svg: &ParsedSvg,
        _size: impl Into<SvgSize>,
    ) -> Result<Arc<RenderImage>, usvg::Error> {
        Err(usvg::Error::InvalidSize)
    }

    pub fn render_single_frame(
        &self,
        bytes: &[u8],
        scale_factor: f32,
    ) -> Result<Arc<RenderImage>, usvg::Error> {
        let svg = self.parse_svg(bytes)?;
        self.render_parsed(&svg, scale_factor)
    }

    #[cfg(feature = "svg")]
    pub(crate) fn render_alpha_mask(
        &self,
        params: &RenderSvgParams,
        bytes: Option<&[u8]>,
    ) -> Result<Option<(Size<DevicePixels>, Vec<u8>)>> {
        anyhow::ensure!(!params.size.is_zero(), "can't render at a zero size");

        let render_pixmap = |bytes| {
            let pixmap = self.render_pixmap(bytes, SvgSize::Size(params.size))?;

            let size = Size::new(
                DevicePixels(pixmap.width() as i32),
                DevicePixels(pixmap.height() as i32),
            );
            let alpha_mask = pixmap
                .pixels()
                .iter()
                .map(|p| p.alpha())
                .collect::<Vec<_>>();

            Ok(Some((size, alpha_mask)))
        };

        if let Some(bytes) = bytes {
            render_pixmap(bytes)
        } else if let Some(bytes) = self.asset_source.load(&params.path)? {
            render_pixmap(&bytes)
        } else {
            Ok(None)
        }
    }

    #[cfg(not(feature = "svg"))]
    pub(crate) fn render_alpha_mask(
        &self,
        params: &RenderSvgParams,
        _bytes: Option<&[u8]>,
    ) -> Result<Option<(Size<DevicePixels>, Vec<u8>)>> {
        let _ = &self.asset_source;
        anyhow::ensure!(!params.size.is_zero(), "can't render at a zero size");
        anyhow::bail!("SVG rendering requires the `svg` feature")
    }

    #[cfg(feature = "svg")]
    fn render_pixmap(&self, bytes: &[u8], size: SvgSize) -> Result<Pixmap, usvg::Error> {
        let tree = usvg::Tree::from_data(bytes, self.usvg_options())?;
        rasterize_tree(&tree, size)
    }
}

#[cfg(feature = "svg")]
fn rasterize_tree(tree: &usvg::Tree, size: SvgSize) -> Result<Pixmap, usvg::Error> {
    // Cap the size of the rendered pixmap to avoid texture allocation panics
    // Related issue: #56466
    const MAX_SIZE: f32 = 8192.0;

    let svg_size = tree.size();
    let (mut width, mut height) = match size {
        SvgSize::Size(size) => {
            let scale = i32::from(size.width) as f32 / svg_size.width();
            (svg_size.width() * scale, svg_size.height() * scale)
        }
        SvgSize::ExactSize(size) => (i32::from(size.width) as f32, i32::from(size.height) as f32),
        SvgSize::ScaleFactor(scale) => (svg_size.width() * scale, svg_size.height() * scale),
    };

    if width > MAX_SIZE {
        log::warn!("Attempted to render pixmap where width ({width}) > MAX_SIZE ({MAX_SIZE})");
    }
    if height > MAX_SIZE {
        log::warn!("Attempted to render pixmap where height ({height}) > MAX_SIZE ({MAX_SIZE})");
    }
    let scale = (MAX_SIZE / width).min(MAX_SIZE / height).min(1.0);
    width *= scale;
    height *= scale;

    // Render the SVG to a pixmap with the specified width and height.
    let mut pixmap = resvg::tiny_skia::Pixmap::new(width as u32, height as u32)
        .ok_or(usvg::Error::InvalidSize)?;

    let transform = resvg::tiny_skia::Transform::from_scale(
        width / svg_size.width(),
        height / svg_size.height(),
    );

    resvg::render(tree, transform, &mut pixmap.as_mut());

    Ok(pixmap)
}

#[cfg(feature = "svg")]
const MAX_OWNED_FONT_BYTES: u64 = 64 * 1024 * 1024;

#[cfg(feature = "svg")]
struct FontDatabase {
    database: Arc<usvg::fontdb::Database>,
    owned_faces: HashMap<usvg::fontdb::ID, usvg::fontdb::ID>,
    remaining_owned_bytes: u64,
    fallback_faces: HashMap<(usvg::fontdb::ID, char), Option<usvg::fontdb::ID>>,
}

#[cfg(feature = "svg")]
impl FontDatabase {
    fn owned_face(
        &mut self,
        db: &mut Arc<usvg::fontdb::Database>,
        id: usvg::fontdb::ID,
    ) -> usvg::fontdb::ID {
        let Some(usvg::fontdb::Source::File(path)) = db.face(id).map(|face| face.source.clone())
        else {
            return id;
        };
        if !self.owned_faces.contains_key(&id) {
            self.own_font_file(&path);
        }
        *db = self.database.clone();
        self.owned_faces.get(&id).copied().unwrap_or(id)
    }

    fn own_font_file(&mut self, path: &Path) {
        let file_faces = self
            .database
            .faces()
            .filter(|face| {
                matches!(&face.source, usvg::fontdb::Source::File(face_path) if face_path == path)
            })
            .map(|face| (face.id, face.index))
            .collect::<Vec<_>>();
        let remaining_owned_bytes = self.remaining_owned_bytes;
        let data = std::fs::metadata(path).and_then(|metadata| {
            (metadata.len() <= remaining_owned_bytes)
                .then(|| std::fs::read(path))
                .transpose()
        });
        let owned_ids = match data {
            Ok(Some(data)) if data.len() as u64 <= remaining_owned_bytes => {
                let size = data.len() as u64;
                let owned_ids = Arc::make_mut(&mut self.database)
                    .load_font_source(usvg::fontdb::Source::Binary(Arc::new(data)));
                if !owned_ids.is_empty() {
                    self.remaining_owned_bytes -= size;
                }
                owned_ids
            }
            Ok(_) => Default::default(),
            Err(error) => {
                log::warn!("Failed to read font {path:?}: {error}");
                Default::default()
            }
        };
        for (id, index) in file_faces {
            let owned_id = owned_ids
                .iter()
                .copied()
                .find(|owned_id| {
                    self.database
                        .face(*owned_id)
                        .is_some_and(|face| face.index == index)
                })
                .unwrap_or(id);
            self.owned_faces.insert(id, owned_id);
        }
    }
}

#[cfg(feature = "svg")]
const MAX_CACHED_FALLBACK_FACES: usize = 16 * 1024;

#[cfg(feature = "svg")]
fn cached_fallback_face(
    fontdb: &Mutex<FontDatabase>,
    ch: char,
    fonts: &[usvg::fontdb::ID],
    mut select: impl FnMut(&[usvg::fontdb::ID]) -> Option<usvg::fontdb::ID>,
) -> Option<usvg::fontdb::ID> {
    let Some(base) = fonts.first() else {
        return select(fonts);
    };
    let key = (*base, ch);
    let cached_face = fontdb.lock().fallback_faces.get(&key).copied();
    let face = match cached_face {
        Some(face) => face,
        None => {
            let face = select(&fonts[..1]);
            let fallback_faces = &mut fontdb.lock().fallback_faces;
            if fallback_faces.len() < MAX_CACHED_FALLBACK_FACES {
                fallback_faces.insert(key, face);
            }
            face
        }
    };
    match face {
        Some(face) if fonts.contains(&face) => select(fonts),
        face => face,
    }
}

#[cfg(feature = "svg")]
fn underline_width(group: &usvg::Group) -> f32 {
    group.children().iter().fold(0., |width, node| {
        width
            + match node {
                usvg::Node::Text(text) => text
                    .layouted()
                    .iter()
                    .filter_map(|span| span.underline.as_ref())
                    .fold(0., |width, underline| {
                        width + underline.data().bounds().width()
                    }),
                usvg::Node::Group(group) => underline_width(group),
                usvg::Node::Path(_) | usvg::Node::Image(_) => 0.,
            }
    })
}

#[cfg(feature = "svg")]
fn push_xml_escaped(xml: &mut String, text: &str) {
    for character in text.chars() {
        match character {
            '&' => xml.push_str("&amp;"),
            '<' => xml.push_str("&lt;"),
            '>' => xml.push_str("&gt;"),
            '"' => xml.push_str("&quot;"),
            '\t' | '\n' | '\r' => xml.push(character),
            '\u{0}'..='\u{1f}' | '\u{fffe}' | '\u{ffff}' => {}
            _ => xml.push(character),
        }
    }
}

#[cfg(feature = "svg")]
fn load_bundled_fonts(asset_source: &dyn AssetSource, db: &mut usvg::fontdb::Database) {
    let font_paths = [
        "fonts/ibm-plex-sans/IBMPlexSans-Regular.ttf",
        "fonts/lilex/Lilex-Regular.ttf",
    ];
    for path in font_paths {
        match asset_source.load(path) {
            Ok(Some(data)) => db.load_font_data(data.into_owned()),
            Ok(None) => log::warn!("Bundled font not found: {path}"),
            Err(error) => log::warn!("Failed to load bundled font {path}: {error}"),
        }
    }
}

// fontdb defaults generic families to Microsoft fonts ("Arial", "Times New Roman")
// which aren't installed on most Linux systems. fontconfig normally overrides these,
// but when it fails the defaults remain and all generic family queries return None.
#[cfg(feature = "svg")]
fn fix_generic_font_families(db: &mut usvg::fontdb::Database) {
    use usvg::fontdb::{Family, Query};

    let families_and_fallbacks: &[(Family<'_>, &str)] = &[
        (Family::SansSerif, "IBM Plex Sans"),
        // No serif font bundled; use sans-serif as best available fallback.
        (Family::Serif, "IBM Plex Sans"),
        (Family::Monospace, "Lilex"),
        (Family::Cursive, "IBM Plex Sans"),
        (Family::Fantasy, "IBM Plex Sans"),
    ];

    for (family, fallback_name) in families_and_fallbacks {
        let query = Query {
            families: &[*family],
            ..Default::default()
        };
        if db.query(&query).is_none() {
            match family {
                Family::SansSerif => db.set_sans_serif_family(*fallback_name),
                Family::Serif => db.set_serif_family(*fallback_name),
                Family::Monospace => db.set_monospace_family(*fallback_name),
                Family::Cursive => db.set_cursive_family(*fallback_name),
                Family::Fantasy => db.set_fantasy_family(*fallback_name),
                _ => {}
            }
        }
    }
}

#[cfg(all(test, feature = "svg"))]
mod tests {
    use super::*;
    use std::{borrow::Cow, cell::Cell};
    use usvg::fontdb::{Database, Family, Query};

    const IBM_PLEX_REGULAR: &[u8] =
        include_bytes!("../resources/fonts/ibm-plex-sans/IBMPlexSans-Regular.ttf");
    const LILEX_REGULAR: &[u8] = include_bytes!("../resources/fonts/lilex/Lilex-Regular.ttf");

    #[cfg(unix)]
    #[test]
    fn an_svg_never_reads_a_file_its_image_names() {
        let dir = std::env::temp_dir().join(format!("gpui-svg-href-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let pipe = dir.join("pipe.png");
        let made = std::process::Command::new("mkfifo")
            .arg(&pipe)
            .status()
            .unwrap();
        assert!(made.success());
        let svg = format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="4" height="4"><image width="4" height="4" href="{}"/></svg>"#,
            pipe.display()
        );
        let (sent, parsed) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let renderer = SvgRenderer::new(Arc::new(()));
            let _ = sent.send(renderer.parse_svg(svg.as_bytes()).is_ok());
        });
        let answered = parsed.recv_timeout(std::time::Duration::from_secs(10));
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(
            answered,
            Ok(true),
            "the parse waited on the file its image names"
        );
    }

    #[test]
    fn an_svg_never_decodes_an_image_it_embeds_or_links() {
        fn has_image(group: &usvg::Group) -> bool {
            group.children().iter().any(|node| match node {
                usvg::Node::Image(_) => true,
                usvg::Node::Group(inner) => has_image(inner),
                _ => false,
            })
        }
        let renderer = SvgRenderer::new(Arc::new(()));
        let svg = renderer
            .parse_svg(
                br#"<svg xmlns="http://www.w3.org/2000/svg" width="4" height="4"><g><image width="4" height="4" href="data:image/svg+xml;base64,PHN2ZyB4bWxucz0iaHR0cDovL3d3dy53My5vcmcvMjAwMC9zdmciIHdpZHRoPSI0IiBoZWlnaHQ9IjQiPjxyZWN0IHdpZHRoPSI0IiBoZWlnaHQ9IjQiLz48L3N2Zz4="/></g></svg>"#,
            )
            .unwrap();
        assert!(!has_image(svg.0.root()), "an embedded image is dropped");
    }

    #[test]
    fn parsed_svg_reports_its_declared_size() -> Result<()> {
        let renderer = SvgRenderer::new(Arc::new(()));
        let svg = renderer.parse_svg(
            br#"<svg xmlns="http://www.w3.org/2000/svg" width="48" height="24" viewBox="0 0 8 4"/>"#,
        )?;
        assert_eq!(svg.intrinsic_size(), Size::new(48., 24.));
        Ok(())
    }

    #[test]
    fn renders_parsed_svg_at_requested_size() -> Result<()> {
        let renderer = SvgRenderer::new(Arc::new(()));
        let svg = renderer.parse_svg(
            br#"<svg xmlns="http://www.w3.org/2000/svg" width="24pt" height="12pt"></svg>"#,
        )?;
        let requested_size = Size::new(DevicePixels(24), DevicePixels(12));
        let image = renderer.render_parsed(&svg, SvgSize::ExactSize(requested_size))?;

        assert_eq!(image.size(0), requested_size);
        Ok(())
    }

    #[test]
    fn preserves_aspect_ratio_for_width_constrained_size() -> Result<()> {
        let renderer = SvgRenderer::new(Arc::new(()));
        let svg = renderer.parse_svg(
            br#"<svg xmlns="http://www.w3.org/2000/svg" width="24pt" height="12pt"></svg>"#,
        )?;
        let image = renderer.render_parsed(
            &svg,
            SvgSize::Size(Size::new(DevicePixels(24), DevicePixels(24))),
        )?;

        assert_eq!(image.size(0), Size::new(DevicePixels(24), DevicePixels(12)));
        Ok(())
    }

    #[test]
    fn displacement_map_with_layer_wider_than_filter_region_does_not_panic() -> Result<()> {
        let renderer = SvgRenderer::new(Arc::new(()));
        let image = renderer.render_single_frame(
            br##"<svg xmlns="http://www.w3.org/2000/svg" width="800" height="533.333"><filter id="f" x="-5" y="-5" width="100%" height="100%" filterUnits="userSpaceOnUse" color-interpolation-filters="sRGB"><feFlood flood-color="#808080" result="map"/><feDisplacementMap in="SourceGraphic" in2="map" scale="5" xChannelSelector="R" yChannelSelector="G"/></filter><rect width="8" height="8" transform="translate(557.05 436.333)" filter="url(#f)"/></svg>"##,
            1.,
        )?;

        let size = image.size(0);
        assert_eq!(size, Size::new(DevicePixels(1600), DevicePixels(1066)));
        let rect_center_alpha = (880 * size.width.0 as usize + 1122) * 4 + 3;
        assert_eq!(
            image.as_bytes(0).map(|bytes| bytes[rect_center_alpha]),
            Some(255)
        );
        Ok(())
    }

    #[test]
    fn renders_gzip_compressed_svg() -> Result<()> {
        let svgz = [
            0x1f, 0x8b, 0x08, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0xff, 0xb3, 0x29, 0x2e, 0x4b,
            0x57, 0xa8, 0xc8, 0xcd, 0xc9, 0x2b, 0xb6, 0x55, 0xca, 0x28, 0x29, 0x29, 0xb0, 0xd2,
            0xd7, 0x2f, 0x2f, 0x2f, 0xd7, 0x2b, 0x37, 0xd6, 0xcb, 0x2f, 0x4a, 0xd7, 0x37, 0x32,
            0x30, 0x30, 0xd0, 0x07, 0xaa, 0x50, 0x52, 0x28, 0xcf, 0x4c, 0x29, 0xc9, 0xb0, 0x55,
            0x32, 0x56, 0x52, 0xc8, 0x48, 0xcd, 0x4c, 0xcf, 0x28, 0xb1, 0x55, 0x32, 0x52, 0xd2,
            0xb7, 0x03, 0x00, 0x25, 0x08, 0xdc, 0x66, 0x3e, 0x00, 0x00, 0x00,
        ];
        let image = SvgRenderer::new(Arc::new(())).render_single_frame(&svgz, 1.)?;

        assert_eq!(image.size(0), Size::new(DevicePixels(6), DevicePixels(4)));
        Ok(())
    }

    #[test]
    fn measured_text_width_matches_rasterized_advance() -> Result<()> {
        let renderer = SvgRenderer::new(Arc::new(BundledFonts));
        let font = SvgTextFont {
            family: "IBM Plex Sans",
            size: 40.,
            weight: "normal",
            style: "normal",
        };
        let frame_width = rasterized_text_width(&renderer, "MM")?;
        assert!(frame_width > 0.);

        for text in ["MMMM", " ", "   ", "\u{a0}", "\u{200b}", "M\u{200b}"] {
            let measured = renderer.measure_text_width(text, &font)?;
            let rasterized = rasterized_text_width(&renderer, &format!("M{text}M"))? - frame_width;
            assert!(
                (measured - rasterized).abs() <= 1.,
                "{text:?} measured {measured}px, rasterized {rasterized}px"
            );
        }
        assert_eq!(
            renderer.measure_text_width("M\u{200b}", &font)?,
            renderer.measure_text_width("M", &font)?
        );
        assert!(renderer.measure_text_width("<&\"\u{1}>", &font)? > 0.);
        Ok(())
    }

    #[test]
    fn owns_font_bytes_within_budget() -> Result<()> {
        let font_path = |name| {
            std::env::temp_dir().join(format!(
                "gpui-svg-renderer-{}-{name}.ttf",
                std::process::id()
            ))
        };
        let (plex_path, lilex_path) = (font_path("plex"), font_path("lilex"));
        std::fs::write(&plex_path, IBM_PLEX_REGULAR)?;
        std::fs::write(&lilex_path, LILEX_REGULAR)?;
        let mut database = Database::new();
        database.load_font_file(&plex_path)?;
        database.load_font_file(&lilex_path)?;
        let mut fonts = FontDatabase {
            database: Arc::new(database),
            owned_faces: HashMap::default(),
            remaining_owned_bytes: IBM_PLEX_REGULAR.len() as u64,
            fallback_faces: HashMap::default(),
        };
        let mut db = fonts.database.clone();
        let face_ids = db.faces().map(|face| face.id).collect::<Vec<_>>();
        let (plex_id, lilex_id) = (face_ids[0], face_ids[1]);

        let owned_plex_id = fonts.owned_face(&mut db, plex_id);
        let owned_lilex_id = fonts.owned_face(&mut db, lilex_id);
        std::fs::write(&plex_path, b"changed")?;
        let data_len = |id| db.with_face_data(id, |data, _| data.len());
        let data_lens = (data_len(plex_id), data_len(owned_plex_id));
        std::fs::remove_file(&plex_path)?;
        std::fs::remove_file(&lilex_path)?;

        assert_eq!(data_lens, (Some(7), Some(IBM_PLEX_REGULAR.len())));
        assert_eq!(owned_lilex_id, lilex_id);
        assert_eq!(fonts.remaining_owned_bytes, 0);
        assert_eq!(fonts.owned_face(&mut db, plex_id), owned_plex_id);
        Ok(())
    }

    #[test]
    fn fallback_faces_are_remembered_until_excluded() {
        let database = db_with_bundled_fonts();
        let face_ids = database.faces().map(|face| face.id).collect::<Vec<_>>();
        let (base, fallback) = (face_ids[0], face_ids[1]);
        let fontdb = Mutex::new(FontDatabase {
            database: Arc::new(database),
            owned_faces: HashMap::default(),
            remaining_owned_bytes: 0,
            fallback_faces: HashMap::default(),
        });
        let selections = Cell::new(0);
        let fallback_face = |ch, fonts: &[usvg::fontdb::ID]| {
            cached_fallback_face(&fontdb, ch, fonts, |excluded| {
                selections.set(selections.get() + 1);
                (!excluded.contains(&fallback)).then_some(fallback)
            })
        };

        assert_eq!(fallback_face('x', &[base]), Some(fallback));
        assert_eq!(fallback_face('x', &[base]), Some(fallback));
        assert_eq!(selections.get(), 1);
        assert_eq!(fallback_face('x', &[base, fallback]), None);
        assert_eq!(selections.get(), 2);
        assert_eq!(fallback_face('y', &[base, fallback]), None);
        assert_eq!(selections.get(), 4);
        assert_eq!(fallback_face('y', &[base]), Some(fallback));
        assert_eq!(selections.get(), 4);
    }

    fn db_with_bundled_fonts() -> Database {
        let mut db = Database::new();
        db.load_font_data(IBM_PLEX_REGULAR.to_vec());
        db.load_font_data(LILEX_REGULAR.to_vec());
        db
    }

    #[test]
    fn text_with_split_glyph_clusters_in_mixed_fonts_does_not_panic() {
        let mut db = Database::new();
        db.load_font_data(IBM_PLEX_REGULAR.to_vec());
        db.load_font_data(LILEX_REGULAR.to_vec());
        let options = usvg::Options {
            fontdb: std::sync::Arc::new(db),
            ..Default::default()
        };

        // A base letter followed by a stack of combining marks. Under HarfBuzz's
        // default cluster merging every mark glyph shares the base's byte index,
        // which is the "glyph splitting" condition that triggered the panic. The
        // chunk must use two different fonts so the buggy merge path runs.
        let zalgo = "e\u{0301}\u{0302}\u{0303}\u{0304}\u{0306}\u{0307}\u{0308}\u{030a}";
        let svg = format!(
            r#"<svg viewBox="0 0 200 200" xmlns="http://www.w3.org/2000/svg"><text font-family="Lilex" font-size="32">{zalgo}<tspan font-family="IBM Plex Sans">{zalgo}</tspan></text></svg>"#
        );

        // Before the fix this aborts via panic with a message like
        // "removal index (is 5) should be < len (is 5)".
        usvg::Tree::from_data(svg.as_bytes(), &options)
            .expect("SVG with mixed-font text should parse");
    }

    #[test]
    fn test_is_emoji_presentation() {
        let cases = [
            ("a", false),
            ("Z", false),
            ("1", false),
            ("#", false),
            ("*", false),
            ("漢", false),
            ("中", false),
            ("カ", false),
            ("©", false),
            ("♥", false),
            ("😀", true),
            ("✅", true),
            ("\u{1f6d7}", true),
            ("\u{1f6d8}", false),
            ("\u{1fae9}", true),
            ("\u{1faea}", false),
            ("🇺🇸", true),
            // SVG fallback is not cluster-aware yet
            ("©️", false),
            ("♥️", false),
            ("1️⃣", false),
        ];
        for (s, expected) in cases {
            assert_eq!(
                is_emoji_presentation(s.chars().next().unwrap()),
                expected,
                "for char {:?}",
                s
            );
        }
    }

    #[test]
    fn fix_generic_font_families_sets_all_families() {
        let mut db = db_with_bundled_fonts();
        fix_generic_font_families(&mut db);

        let families = [
            Family::SansSerif,
            Family::Serif,
            Family::Monospace,
            Family::Cursive,
            Family::Fantasy,
        ];

        for family in families {
            let query = Query {
                families: &[family],
                ..Default::default()
            };
            assert!(
                db.query(&query).is_some(),
                "Expected generic family {family:?} to resolve after fix_generic_font_families"
            );
        }
    }

    #[test]
    fn test_select_emoji_font_skips_family_without_glyph() {
        let db = db_with_bundled_fonts();

        let ibm_plex_sans = db
            .query(&usvg::fontdb::Query {
                families: &[usvg::fontdb::Family::Name("IBM Plex Sans")],
                weight: usvg::fontdb::Weight(400),
                stretch: usvg::fontdb::Stretch::Normal,
                style: usvg::fontdb::Style::Normal,
            })
            .unwrap();
        let lilex = db
            .query(&usvg::fontdb::Query {
                families: &[usvg::fontdb::Family::Name("Lilex")],
                weight: usvg::fontdb::Weight(400),
                stretch: usvg::fontdb::Stretch::Normal,
                style: usvg::fontdb::Style::Normal,
            })
            .unwrap();
        let selected = select_emoji_font('│', &[], &db, &["IBM Plex Sans", "Lilex"]).unwrap();

        assert_eq!(selected, lilex);
        assert!(!font_has_char(&db, ibm_plex_sans, '│'));
        assert!(font_has_char(&db, selected, '│'));
    }

    #[test]
    fn fix_generic_font_families_monospace_resolves_to_lilex() {
        let mut db = db_with_bundled_fonts();
        fix_generic_font_families(&mut db);

        let query = Query {
            families: &[Family::Monospace],
            ..Default::default()
        };
        let id = db.query(&query).expect("Monospace should resolve");
        let face = db.face(id).expect("Face should exist");
        assert!(
            face.families.iter().any(|(name, _)| name.contains("Lilex")),
            "Monospace should map to Lilex, got {:?}",
            face.families
        );
    }

    struct BundledFonts;

    impl AssetSource for BundledFonts {
        fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
            Ok(match path {
                "fonts/ibm-plex-sans/IBMPlexSans-Regular.ttf" => {
                    Some(Cow::Borrowed(IBM_PLEX_REGULAR))
                }
                "fonts/lilex/Lilex-Regular.ttf" => Some(Cow::Borrowed(LILEX_REGULAR)),
                _ => None,
            })
        }

        fn list(&self, _path: &str) -> Result<Vec<SharedString>> {
            Ok(Vec::new())
        }
    }

    fn rasterized_text_width(renderer: &SvgRenderer, text: &str) -> Result<f32> {
        let svg = format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="400" height="60"><text xml:space="preserve" x="10" y="45" font-family="IBM Plex Sans" font-size="40">{text}</text></svg>"#
        );
        let pixmap = renderer.render_pixmap(svg.as_bytes(), SvgSize::ScaleFactor(1.))?;
        let width = pixmap.width() as usize;
        let inked_columns = (0..width)
            .filter(|column| {
                pixmap
                    .pixels()
                    .iter()
                    .skip(*column)
                    .step_by(width)
                    .any(|pixel| pixel.alpha() > 0)
            })
            .collect::<Vec<_>>();
        Ok(match (inked_columns.first(), inked_columns.last()) {
            (Some(first), Some(last)) => (last - first + 1) as f32,
            _ => 0.,
        })
    }
}
