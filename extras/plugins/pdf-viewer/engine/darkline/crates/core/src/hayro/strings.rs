//! PDF text strings, dates and versions.

use hayro_interpret::hayro_syntax::PdfVersion;
use hayro_interpret::hayro_syntax::object::DateTime;

/// PDFDocEncoding 0x80..=0xA0 (the rest matches Latin-1 closely enough).
const PDF_DOC_HIGH: [char; 33] = [
    '\u{2022}', '\u{2020}', '\u{2021}', '\u{2026}', '\u{2014}', '\u{2013}', '\u{0192}', '\u{2044}', '\u{2039}', '\u{203A}', '\u{2212}',
    '\u{2030}', '\u{201E}', '\u{201C}', '\u{201D}', '\u{2018}', '\u{2019}', '\u{201A}', '\u{2122}', '\u{FB01}', '\u{FB02}', '\u{0141}',
    '\u{0152}', '\u{0160}', '\u{0178}', '\u{017D}', '\u{0131}', '\u{0142}', '\u{0153}', '\u{0161}', '\u{017E}', '\u{FFFD}', '\u{20AC}',
];

/// PDFDocEncoding 0x18..=0x1F (ISO 32000-1 Annex D): the accents PDF's own encoding puts where
/// Latin-1 has control characters. They were dropped, with every other control character, by the
/// display decoder; a script or a form value must keep them.
const PDF_DOC_LOW: [char; 8] = ['\u{02D8}', '\u{02C7}', '\u{02C6}', '\u{02D9}', '\u{02DD}', '\u{02DB}', '\u{02DA}', '\u{02DC}'];

/// Decode a PDF text string as it is: UTF-16BE or UTF-16LE with a byte-order mark, UTF-8 with a
/// byte-order mark, else PDFDocEncoding (Annex D, 0x18-0x1F and 0x80-0xA0 included).
///
/// Never trims or strips: a NUL ends nothing, a line feed stays, and a lone UTF-16 surrogate
/// becomes U+FFFD instead of cutting the string short. `/JS`, `/V`, `/DV`, `/T`, `/Opt`, `/TU`
/// and `/MK /CA` are read with it; display text goes through `decode_text_string` after.
pub fn decode_text_raw(b: &[u8]) -> String {
    if let Some(rest) = b.strip_prefix(&[0xFE, 0xFF]) {
        let units: Vec<u16> = rest.as_chunks::<2>().0.iter().map(|c| u16::from_be_bytes([c[0], c[1]])).collect();
        String::from_utf16_lossy(&units)
    } else if let Some(rest) = b.strip_prefix(&[0xFF, 0xFE]) {
        let units: Vec<u16> = rest.as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
        String::from_utf16_lossy(&units)
    } else if let Some(rest) = b.strip_prefix(&[0xEF, 0xBB, 0xBF]) {
        String::from_utf8_lossy(rest).into_owned()
    } else {
        b.iter()
            .map(|&c| match c {
                0x18..=0x1F => PDF_DOC_LOW[(c - 0x18) as usize],
                0x80..=0xA0 => PDF_DOC_HIGH[(c - 0x80) as usize],
                _ => c as char,
            })
            .collect()
    }
}

/// Decode a JavaScript string or stream: a byte-order mark wins, then valid UTF-8 (PDF 2.0 lets
/// a `/JS` string be UTF-8 without one; legacy writers also put UTF-8 there), else PDFDocEncoding.
/// Every space, tab and line break is kept, as a script needs them.
pub fn decode_js_bytes(b: &[u8]) -> String {
    if b.starts_with(&[0xFE, 0xFF]) || b.starts_with(&[0xFF, 0xFE]) || b.starts_with(&[0xEF, 0xBB, 0xBF]) {
        return decode_text_raw(b);
    }
    // A valid ASCII string decodes the same either way; trying UTF-8 first only matters for the
    // multi-byte sequences a PDFDocEncoding byte string can't make sense of.
    match std::str::from_utf8(b) {
        Ok(s) => s.to_string(),
        Err(_) => decode_text_raw(b),
    }
}

/// Decode a PDF text string: UTF-16BE or UTF-8 with a byte-order mark, else PDFDocEncoding.
pub(crate) fn decode_text_string(b: &[u8]) -> String {
    clean(&decode_text_raw(b))
}

/// A text string of paragraphs, as an annotation's `/Contents`: the spec breaks them with
/// carriage returns (ISO 32000-2 12.5.6.2), other writers with line feeds or both; each is one
/// line break here.
pub(crate) fn decode_text_lines(b: &[u8]) -> String {
    clean(&decode_text_raw(b).replace("\r\n", "\n").replace('\r', "\n"))
}

fn clean(s: &str) -> String {
    s.chars().filter(|c| !c.is_control() || *c == '\n').collect::<String>().trim().to_string()
}

/// A PDF date (`D:YYYYMMDDHHmmSSOHH'mm'`, everything after the year optional) as ISO 8601, as
/// [`format_date`] writes it; a time zone only when the date gives one.
pub(crate) fn pdf_date(b: &[u8]) -> Option<String> {
    let s = decode_text_string(b);
    let s = s.strip_prefix("D:").unwrap_or(&s);
    let digits = s.bytes().take_while(u8::is_ascii_digit).count();
    let n = |i: usize, default: u32| s.get(i..i + 2).filter(|_| i + 2 <= digits).and_then(|v| v.parse::<u32>().ok()).unwrap_or(default);
    let year = s.get(..4).filter(|_| digits >= 4)?.parse::<u32>().ok()?;
    let (month, day, hour, minute, second) = (n(4, 1), n(6, 1), n(8, 0), n(10, 0), n(12, 0));
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) || hour > 23 || minute > 59 || second > 60 {
        return None;
    }
    let mut out = format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}");
    let zone = &s[digits..];
    match zone.chars().next() {
        Some('Z') => out.push('Z'),
        Some(sign @ ('+' | '-')) => {
            let z: String = zone[1..].chars().filter(char::is_ascii_digit).collect();
            let (h, m) = (z.get(..2).and_then(|v| v.parse::<u32>().ok()).unwrap_or(0), z.get(2..4).and_then(|v| v.parse::<u32>().ok()).unwrap_or(0));
            out.push_str(&format!("{sign}{h:02}:{m:02}"));
        }
        _ => {}
    }
    Some(out)
}

pub(crate) fn format_date(d: &DateTime) -> String {
    let mut s = format!("{:04}-{:02}-{:02}T{:02}:{:02}:{:02}", d.year, d.month, d.day, d.hour, d.minute, d.second);
    if d.utc_offset_hour == 0 && d.utc_offset_minute == 0 {
        s.push('Z');
    } else {
        let sign = if d.utc_offset_hour < 0 { '-' } else { '+' };
        s.push_str(&format!("{sign}{:02}:{:02}", d.utc_offset_hour.unsigned_abs(), d.utc_offset_minute));
    }
    s
}

pub(crate) fn version(v: PdfVersion) -> String {
    let s = format!("{v:?}");
    // `Pdf17` -> `1.7`
    let digits: String = s.chars().filter(|c| c.is_ascii_digit()).collect();
    match digits.len() {
        2 => format!("{}.{}", &digits[..1], &digits[1..]),
        _ => s,
    }
}
