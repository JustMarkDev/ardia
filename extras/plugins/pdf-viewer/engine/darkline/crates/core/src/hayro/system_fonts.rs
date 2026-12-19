//! Fonts a PDF names but doesn't embed, for the scripts the standard 14 can't draw: a CID font
//! of the Adobe-Japan1, GB1, CNS1 or Korea1 collection gets the system's font for that language
//! (CoreText, DirectWrite, fontconfig, Android's list, through fontique), picked by the font's
//! flags (serif, bold, italic) as Poppler and PDFium do. hayro maps the CIDs to the substitute's
//! glyphs through Unicode (the collection's UCS2 CMap). The system's font list is read on the
//! first such font and never otherwise; everything else goes to hayro's own resolver.
//!
//! The editor sets text a document's fonts lack (a form value in Japanese) in the system's font
//! for it too (`covering`).

use fontique::{
    Attributes, Collection, CollectionOptions, FallbackKey, FontStyle, FontWeight, FontWidth,
    GenericFamily, Language, QueryFamily, QueryStatus, Script, SourceCache,
};
use hayro_interpret::FontResolverFn;
use hayro_interpret::font::{FallbackFontQuery, FontData, FontQuery};
use hayro_interpret::hayro_cmap::CidFamily;
use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};

/// What a substitute is chosen by: the language, and serif, bold, italic.
type Key = (&'static str, bool, bool, bool);

struct System {
    collection: Collection,
    sources: SourceCache,
    chosen: HashMap<Key, Option<(FontData, u32)>>,
    /// `named`'s answers: (the family's letters and digits, bold, italic).
    named: HashMap<(String, bool, bool), Option<(FontData, u32)>>,
}

static SYSTEM: OnceLock<Mutex<System>> = OnceLock::new();

/// `base`, with the system's fonts for non-embedded Chinese, Japanese and Korean fonts.
pub(crate) fn resolver(base: FontResolverFn) -> FontResolverFn {
    Arc::new(move |query| {
        if let FontQuery::Fallback(f) = query
            && let Some(found) = cjk(f)
        {
            return Some(found);
        }
        base(query)
    })
}

/// The language a CID collection is written in, and a character its fonts must have.
fn language(f: &FallbackFontQuery) -> Option<(&'static str, char)> {
    Some(match f.character_collection.as_ref()?.family {
        CidFamily::AdobeJapan1 => ("ja", 'あ'),
        CidFamily::AdobeGB1 => ("zh-CN", '中'),
        CidFamily::AdobeCNS1 => ("zh-TW", '體'),
        CidFamily::AdobeKorea1 => ("ko", '한'),
        _ => return None,
    })
}

/// Names of CJK serif designs (Mincho, Song, Ming, Myeongjo, Batang), as against Gothic and Hei,
/// in a family's or a PDF font's name (KozMinPr6N, Ryumin, STSong, MSung), as Poppler reads them.
fn serif_name(name: &str) -> bool {
    let f = name.to_ascii_lowercase();
    ["serif", "mincho", "minpr", "heiseimin", "ryumin", "song", "ming", "sung", "myeong", "myungjo", "batang", "明朝"].iter().any(|n| f.contains(n)) && !f.contains("sans")
}

fn system() -> &'static Mutex<System> {
    SYSTEM.get_or_init(|| {
        Mutex::new(System { collection: Collection::new(CollectionOptions { shared: false, system_fonts: true }), sources: SourceCache::default(), chosen: HashMap::new(), named: HashMap::new() })
    })
}

/// A regular face of the system's fonts that has `c`: of the fallback families for its script
/// (`script`, ISO 15924: `Arab`, `Hani`), with `lang` (BCP 47) choosing among Han's, else of the
/// sans-serif ones, else of any family (Android's CJK family is listed by a PostScript name
/// fontique doesn't match, so it's no script's fallback there). Never Apple's LastResort, whose
/// placeholder glyphs "have" every character.
pub(crate) fn covering(c: char, script: [u8; 4], lang: Option<&str>) -> Option<(FontData, u32)> {
    let mut s = system().lock().unwrap_or_else(|e| e.into_inner());
    let System { collection, sources, .. } = &mut *s;
    let lang = lang.and_then(|l| Language::parse(l).ok());
    let mut families: Vec<_> = collection.fallback_families(FallbackKey::new(Script::from_bytes(script), lang.as_ref())).collect();
    families.extend(collection.generic_families(GenericFamily::SansSerif));
    let all: Vec<_> = collection.family_ids().collect();
    for mut families in [families, all] {
        families.retain(|id| !collection.family_name(*id).is_some_and(|n| n.contains("LastResort")));
        let mut query = collection.query(sources);
        query.set_families(families.into_iter().map(QueryFamily::Id));
        query.set_attributes(Attributes::new(FontWidth::NORMAL, FontStyle::Normal, FontWeight::NORMAL));
        let mut found = None;
        query.matches_with(|font| {
            if font.charmap().is_some_and(|m| m.map(c).is_some()) {
                found = Some((Arc::new(font.blob.clone()) as FontData, font.index));
                QueryStatus::Stop
            } else {
                QueryStatus::Continue
            }
        });
        if found.is_some() {
            return found;
        }
    }
    None
}

/// The face of the system's family named `family` (compared by its letters and digits, case
/// aside: "TimesNewRoman" is Times New Roman) nearest that weight and slant; none when the system
/// has no such family. The family list is read once; each answer is kept.
pub(crate) fn named(family: &str, bold: bool, italic: bool) -> Option<(FontData, u32)> {
    let key: String = family.chars().filter(char::is_ascii_alphanumeric).flat_map(char::to_lowercase).collect();
    if key.is_empty() {
        return None;
    }
    let mut s = system().lock().unwrap_or_else(|e| e.into_inner());
    if let Some(found) = s.named.get(&(key.clone(), bold, italic)) {
        return found.clone();
    }
    let System { collection, sources, named, .. } = &mut *s;
    let same = |n: &str| n.chars().filter(char::is_ascii_alphanumeric).flat_map(char::to_lowercase).eq(key.chars());
    let mut ids: Vec<_> = collection.family_ids().collect();
    ids.retain(|id| collection.family_name(*id).is_some_and(same));
    let mut found = None;
    if !ids.is_empty() {
        let mut query = collection.query(sources);
        query.set_families(ids.into_iter().map(QueryFamily::Id));
        let style = if italic { FontStyle::Italic } else { FontStyle::Normal };
        query.set_attributes(Attributes::new(FontWidth::NORMAL, style, if bold { FontWeight::BOLD } else { FontWeight::NORMAL }));
        query.matches_with(|font| {
            found = Some((Arc::new(font.blob.clone()) as FontData, font.index));
            QueryStatus::Stop
        });
    }
    named.insert((key, bold, italic), found.clone());
    found
}

fn cjk(f: &FallbackFontQuery) -> Option<(FontData, u32)> {
    let (lang, probe) = language(f)?;
    let bold = f.is_bold || f.font_weight >= 600;
    let serif = f.is_serif || [&f.post_script_name, &f.font_name, &f.font_family].iter().any(|n| n.as_deref().is_some_and(serif_name));
    let key = (lang, serif, bold, f.is_italic);
    let mut s = system().lock().unwrap_or_else(|e| e.into_inner());
    if let Some(found) = s.chosen.get(&key) {
        return found.clone();
    }
    let System { collection, sources, chosen, .. } = &mut *s;
    let fallback = FallbackKey::new(Script::from_bytes(*b"Hani"), Language::parse(lang).ok().as_ref());
    let mut families: Vec<_> = collection.fallback_families(fallback).collect();
    // The flags' design first: serif families for a serif font, the others otherwise.
    families.sort_by_key(|id| collection.family_name(*id).is_some_and(serif_name) != serif);
    let mut query = collection.query(sources);
    query.set_families(families.into_iter().map(QueryFamily::Id));
    let style = if f.is_italic { FontStyle::Italic } else { FontStyle::Normal };
    query.set_attributes(Attributes::new(FontWidth::NORMAL, style, if bold { FontWeight::BOLD } else { FontWeight::NORMAL }));
    let mut found = None;
    query.matches_with(|font| {
        if font.charmap().is_some_and(|c| c.map(probe).is_some()) {
            found = Some((Arc::new(font.blob.clone()) as FontData, font.index));
            QueryStatus::Stop
        } else {
            QueryStatus::Continue
        }
    });
    chosen.insert(key, found.clone());
    found
}
