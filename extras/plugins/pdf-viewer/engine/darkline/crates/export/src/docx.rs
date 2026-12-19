//! Word (.docx): the document model as WordprocessingML, written by hand into a zip. Flowing
//! text only: Word's own styles (Title, Heading 1-6, so the navigation pane and a contents table
//! work), real lists (numbering.xml), tables, figures as their page region rendered, footnotes,
//! links (to the web, and to the headings they point at) and right-to-left paragraphs.

use crate::model::{Block, CellSpan, Link, Span};
use crate::page::is_rtl;
use crate::{Flow, Options};
use reader_core::{CancelToken, DocInfo, Document, Error, ErrorKind, PixelRect, Rect, RenderRequest, Result};
use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;
use std::io::Write as _;

/// Points to twentieths of a point (Word's page and table measures).
const TWIPS: f32 = 20.0;
/// Points to English Metric Units (a drawing's size).
const EMU: f32 = 12_700.0;
/// The page's margins, an inch each side.
const MARGIN: f32 = 72.0;
/// Word's largest page side, 22 inches (a map's sheet is cut to it).
const MAX_SIDE: f32 = 1584.0;
/// A table cell's margin each side, in twips (TableNormal's).
const CELL_MARGIN: f32 = 108.0;
/// Figures are drawn at 144 dpi, and at most this many pixels on their longer side.
const FIGURE_SCALE: f32 = 2.0;
const FIGURE_MAX_PX: f32 = 2400.0;

const NS: &str = r#"xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships""#;
const REL: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
/// A drawing's namespaces (a figure in the body, a logo in the header).
const DRAWING: &str = r#"xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:pic="http://schemas.openxmlformats.org/drawingml/2006/picture""#;

/// A .docx of a flow (figures drawn from their regions). Returns the file, the media it holds
/// and the characters of text written.
pub(crate) fn write(flow: &Flow, doc: &Document, opts: &Options, cancel: &CancelToken) -> Result<(Vec<u8>, Vec<String>, usize)> {
    let info = doc.info();
    let size = (0..doc.page_count()).find_map(|p| doc.page_size(p).ok()).map(|s| (s.w.min(MAX_SIDE), s.h.min(MAX_SIDE))).unwrap_or((612.0, 792.0));
    let mut w = Writer { width: (size.0 - 2.0 * MARGIN).max(144.0), body: body_type(doc, &flow.pages), ..Default::default() };
    // Headings' bookmarks (`_h{i}`), where links to their pages go: each one's page and top.
    w.headings = flow.blocks.iter().filter(|b| matches!(b.block, Block::Title(_) | Block::Heading { .. })).map(|b| b.source.first().map_or((usize::MAX, 0.0), |s| (s.page, s.rect.y0))).collect();
    w.notes = flow.blocks.iter().filter_map(|b| match b.block { Block::Footnote { n, referenced: true, .. } => Some(n), _ => None }).collect();
    let blocks: Vec<&Block> = flow.blocks.iter().map(|b| &b.block).collect();

    let mut body = String::new();
    let (mut heading, mut first_page) = (0, true);
    for fb in &flow.blocks {
        let (b, region) = (&fb.block, &fb.region);
        if cancel.is_cancelled() {
            return Err(Error::cancelled());
        }
        match b {
            Block::Page { .. } => {
                if opts.page_breaks && !first_page {
                    body.push_str(r#"<w:p><w:r><w:br w:type="page"/></w:r></w:p>"#);
                }
                first_page = false;
            }
            Block::Title(t) | Block::Heading { text: t, .. } => {
                let style = match b { Block::Heading { level, .. } => format!("Heading{}", (*level).clamp(1, 6)), _ => "Title".into() };
                let mark = format!("_h{heading}");
                let runs = w.runs(t);
                let _ = write!(body, r#"<w:p>{}<w:bookmarkStart w:id="{heading}" w:name="{mark}"/>{runs}<w:bookmarkEnd w:id="{heading}"/></w:p>"#, ppr(&style, None, rtl(&crate::model::plain(t)), None));
                heading += 1;
            }
            Block::Para(t) => w.para(&mut body, "Normal", t, None),
            Block::Caption(t) => w.para(&mut body, "Caption", t, None),
            Block::List { ordered, items } => {
                // A list's own numbering: decimal for numbered items (from its first number), a
                // bullet for the others.
                let start = items.iter().find_map(|(_, n, _)| *n).unwrap_or(1);
                let decimal = ordered.then(|| w.num(1, start));
                let bullet = w.num(0, 1);
                for (depth, n, t) in items {
                    let id = match (decimal, n) {
                        (Some(d), Some(_)) => d,
                        _ => bullet,
                    };
                    w.para(&mut body, "ListParagraph", t, Some((*depth, id)));
                }
            }
            Block::Code(lines) => {
                let mut runs = String::new();
                for (k, l) in lines.iter().enumerate() {
                    if k > 0 {
                        runs.push_str("<w:r><w:br/></w:r>");
                    }
                    runs.push_str(&run(l, "", false));
                    w.chars += l.chars().count();
                }
                let _ = write!(body, "<w:p>{}{runs}</w:p>", ppr("Code", None, false, None));
            }
            Block::Table { rows, header_rows, spans, widths, .. } => w.table(&mut body, rows, *header_rows, spans, widths),
            Block::Figure { alt, .. } => {
                let Some((page, rect)) = region else { continue };
                if let Some(p) = w.figure(doc, *page, *rect, alt, cancel)? {
                    let _ = write!(body, r#"<w:p>{}{p}</w:p>"#, ppr("Normal", None, false, Some("center")));
                }
            }
            Block::Footnote { n, text, referenced: true, .. } => {
                // Its links are the footnotes part's own relationships.
                let body_links = std::mem::replace(&mut w.links, std::mem::take(&mut w.note_links));
                let runs = w.runs(text);
                w.note_links = std::mem::replace(&mut w.links, body_links);
                w.footnotes.push((*n, runs));
            }
            Block::Footnote { mark, text, .. } => {
                let mut t = text.clone();
                if !mark.is_empty() {
                    t.insert(0, Span { text: format!("{mark} "), ..Default::default() });
                }
                w.para(&mut body, "Normal", &t, None);
            }
        }
    }
    if cancel.is_cancelled() {
        return Err(Error::cancelled());
    }
    let ([header, footer], logos) = furniture(doc, flow, w.width);
    (w.header, w.footer) = (header, footer);
    // Each band's logos above its lines, drawn from their place on the page.
    for (b, band_logos) in logos.iter().enumerate() {
        let mut pics = String::new();
        for &(page, rect, jc) in band_logos {
            if let Some(p) = w.figure(doc, page, rect, "", cancel)? {
                let _ = write!(pics, r#"<w:p><w:pPr><w:spacing w:after="0"/><w:jc w:val="{jc}"/></w:pPr>{p}</w:p>"#);
            }
        }
        let band = if b == 0 { &mut w.header } else { &mut w.footer };
        if let Some(x) = band.as_mut() {
            x.insert_str(0, &pics);
        }
    }
    let _ = write!(
        body,
        r#"<w:sectPr>{}{}<w:pgSz w:w="{}" w:h="{}"{}/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440" w:header="720" w:footer="720" w:gutter="0"/></w:sectPr>"#,
        if w.header.is_some() { r#"<w:headerReference w:type="default" r:id="rIdHeader"/>"# } else { "" },
        if w.footer.is_some() { r#"<w:footerReference w:type="default" r:id="rIdFooter"/>"# } else { "" },
        (size.0 * TWIPS).round(),
        (size.1 * TWIPS).round(),
        if size.0 > size.1 { r#" w:orient="landscape""# } else { "" }
    );
    zip(&w, &body, &info, &blocks, cancel).map(|bytes| (bytes, w.media.iter().map(|(n, _)| format!("word/media/{n}")).collect(), w.chars))
}

#[derive(Default)]
struct Writer {
    /// The text's width on the page, in points (figures fit it; tables span it).
    width: f32,
    /// The body's type: its size in points and the font it's set in (Word's styles follow it).
    body: (f32, &'static str),
    /// Each heading's page and top (its bookmark is `_h` and its index).
    headings: Vec<(usize, f32)>,
    /// Footnotes the text refers to (the others are paragraphs where they were).
    notes: HashSet<u32>,
    footnotes: Vec<(u32, String)>,
    /// Lists' numbering instances: (abstract numbering, start).
    nums: Vec<(u8, u32)>,
    /// Relationships after the fixed ones: hyperlinks' targets, then images.
    links: Vec<String>,
    /// The footnotes' hyperlinks' targets (their part's relationships).
    note_links: Vec<String>,
    media: Vec<(String, Vec<u8>)>,
    chars: usize,
    /// The running heads and feet, as the header's and footer's paragraphs.
    header: Option<String>,
    footer: Option<String>,
}

impl Writer {
    fn para(&mut self, out: &mut String, style: &str, t: &[Span], list: Option<(u8, usize)>) {
        let runs = self.runs(t);
        let _ = write!(out, "<w:p>{}{runs}</w:p>", ppr(style, list, rtl(&crate::model::plain(t)), None));
    }

    /// A numbering instance of abstract numbering `abs` (0 bullets, 1 decimal) from `start`.
    fn num(&mut self, abs: u8, start: u32) -> usize {
        self.nums.push((abs, start));
        self.nums.len()
    }

    /// Inline text as runs: links around the spans they cover, footnote references in place of
    /// their marks.
    fn runs(&mut self, spans: &[Span]) -> String {
        let mut out = String::new();
        let mut i = 0;
        while i < spans.len() {
            let target = match &spans[i].link {
                Some(Link::Page(p, top)) => self.heading_at(*p, *top).map(|h| format!(r#"w:anchor="_h{h}""#)),
                Some(Link::Uri(u)) if safe_link(u) => {
                    self.links.push(u.clone());
                    Some(format!(r#"r:id="rIdL{}""#, self.links.len()))
                }
                _ => None,
            };
            if let Some(target) = target {
                let mut j = i;
                while j < spans.len() && spans[j].link == spans[i].link {
                    j += 1;
                }
                let inner: String = spans[i..j].iter().map(|s| self.span(s, true)).collect();
                let _ = write!(out, r#"<w:hyperlink {target} w:history="1">{inner}</w:hyperlink>"#);
                i = j;
                continue;
            }
            let s = self.span(&spans[i], false);
            out.push_str(&s);
            i += 1;
        }
        out
    }

    /// The heading a link to page `page` (at `top`) goes to: the first on the page from just
    /// above the destination, as Markdown's anchors are chosen.
    fn heading_at(&self, page: usize, top: Option<f32>) -> Option<usize> {
        let on = self.headings.iter().enumerate().filter(|(_, h)| h.0 == page);
        match top {
            Some(t) => on.filter(|(_, h)| h.1 >= t - 40.0 && h.1 <= t + 80.0).min_by(|a, b| a.1.1.total_cmp(&b.1.1)).map(|(i, _)| i),
            None => on.map(|(i, _)| i).next(),
        }
    }

    fn span(&mut self, s: &Span, link: bool) -> String {
        if let Some(n) = s.note {
            if self.notes.contains(&n) {
                return format!(r#"<w:r><w:rPr><w:rStyle w:val="FootnoteReference"/></w:rPr><w:footnoteReference w:id="{n}"/></w:r>"#);
            }
            return run(&s.text, r#"<w:vertAlign w:val="superscript"/>"#, false);
        }
        self.chars += s.text.chars().count();
        let mut rpr = String::new();
        if link {
            rpr.push_str(r#"<w:rStyle w:val="Hyperlink"/>"#);
        } else if s.code {
            rpr.push_str(r#"<w:rStyle w:val="CodeChar"/>"#);
        }
        if s.bold {
            rpr.push_str("<w:b/><w:bCs/>");
        }
        if s.italic {
            rpr.push_str("<w:i/><w:iCs/>");
        }
        if s.sup {
            rpr.push_str(r#"<w:vertAlign w:val="superscript"/>"#);
        }
        run(&s.text, &rpr, s.text.chars().any(is_rtl))
    }

    fn table(&mut self, out: &mut String, rows: &[Vec<String>], header_rows: usize, spans: &[CellSpan], widths: &[f32]) {
        let n = rows.iter().map(|r| r.len()).max().unwrap_or(0).max(1);
        // Columns share the text's width as on the page when measured, else by their longest cell
        // (3 to 40 characters' worth), so a column of words isn't squeezed to a letter a line
        // beside a column of digits.
        let want: Vec<f32> = if widths.len() == n {
            widths.iter().map(|w| w.max(0.01)).collect()
        } else {
            (0..n).map(|c| rows.iter().filter_map(|r| r.get(c)).map(|t| t.trim().chars().count()).max().unwrap_or(0).clamp(3, 40) as f32).collect()
        };
        // Each column at least its longest word (as wide as Arial sets it, a bold header's 12% wider;
        // an amount with its currency sign) and the cells' margins and borders, the rest shared as
        // above: Word breaks no word or figure. A table whose words don't fit the text's width at
        // the body's size is set smaller, down to 6 points, then runs on into the margin.
        let margins = 2.0 * CELL_MARGIN / TWIPS + 2.0;
        let longest: Vec<f32> = (0..n)
            .map(|c| {
                let own = |k: &usize| !spans.iter().any(|s| s.row == *k && s.col == c && s.cols > 1);
                let ems = |k: usize, t: &str| words(t).iter().map(|w| w.chars().map(em).sum::<f32>()).fold(0.0, f32::max) * if k < header_rows { 1.12 } else { 1.0 };
                rows.iter().enumerate().filter(|(k, _)| own(k)).filter_map(|(k, r)| r.get(c).map(|t| ems(k, t))).fold(0.0, f32::max)
            })
            .collect();
        let ems: f32 = longest.iter().sum();
        // In Word's half points, rounded down (rounded up, a word wouldn't fit after all).
        let size = if ems * self.body.0 + n as f32 * margins <= self.width { self.body.0 } else { (((self.width - n as f32 * margins) / ems * 2.0).floor() / 2.0).clamp(6.0, self.body.0) };
        let floors: Vec<f32> = longest.iter().map(|l| (l * size + margins).min(0.6 * self.width)).collect();
        let room = self.width.max(floors.iter().sum());
        // Columns whose share is under their floor take it; the others share what's left.
        let mut held = vec![false; n];
        let (mut left, mut shares) = (room, want.iter().sum::<f32>());
        loop {
            let under: Vec<usize> = (0..n).filter(|&c| !held[c] && shares > 0.0 && left * want[c] / shares < floors[c]).collect();
            if under.is_empty() {
                break;
            }
            for c in under {
                held[c] = true;
                left -= floors[c];
                shares -= want[c];
            }
        }
        let cols: Vec<u32> = (0..n).map(|c| (if held[c] || shares <= 0.0 { floors[c] } else { left * want[c] / shares } * TWIPS).ceil() as u32).collect();
        let small = if size < self.body.0 { format!(r#"<w:sz w:val="{0}"/><w:szCs w:val="{0}"/>"#, (size * 2.0).round()) } else { String::new() };
        // A right-to-left table's columns are in reading order: Word sets its first at the right.
        let bidi = if crate::tables::first_strong_rtl(rows.iter().flatten()) { "<w:bidiVisual/>" } else { "" };
        let _ = write!(out, r#"<w:tbl><w:tblPr><w:tblStyle w:val="TableGrid"/>{bidi}<w:tblW w:w="{}" w:type="dxa"/><w:tblLook w:val="04A0" w:firstRow="1" w:lastRow="0" w:firstColumn="0" w:lastColumn="0" w:noHBand="0" w:noVBand="1"/></w:tblPr><w:tblGrid>"#, cols.iter().sum::<u32>());
        for col in &cols {
            let _ = write!(out, r#"<w:gridCol w:w="{col}"/>"#);
        }
        out.push_str("</w:tblGrid>");
        for (k, r) in rows.iter().enumerate() {
            let head = k < header_rows;
            out.push_str("<w:tr>");
            if head {
                out.push_str("<w:trPr><w:tblHeader/></w:trPr>");
            }
            let mut c = 0;
            while c < n {
                // A cell over several columns is one, over several rows its first and the rest
                // continuing it (each as wide).
                let span = spans.iter().find(|s| s.col == c && (s.row..s.row + s.rows).contains(&k));
                let (cols_over, merge) = match span {
                    Some(s) if s.rows > 1 => (s.cols, if s.row == k { r#"<w:vMerge w:val="restart"/>"# } else { "<w:vMerge/>" }),
                    Some(s) => (s.cols, ""),
                    None => (1, ""),
                };
                let cols_over = cols_over.clamp(1, n - c);
                let width: u32 = cols[c..c + cols_over].iter().sum();
                let grid = if cols_over > 1 { format!(r#"<w:gridSpan w:val="{cols_over}"/>"#) } else { String::new() };
                let text = if span.is_some_and(|s| s.row != k) { "" } else { r.get(c).map(|t| t.trim()).unwrap_or("") };
                self.chars += text.chars().count();
                let rpr = format!("{}{small}", if head { "<w:b/><w:bCs/>" } else { "" });
                let runs = if text.is_empty() { String::new() } else { run(text, &rpr, text.chars().any(is_rtl)) };
                let _ = write!(out, r#"<w:tc><w:tcPr><w:tcW w:w="{width}" w:type="dxa"/>{grid}{merge}</w:tcPr><w:p>{}{runs}</w:p></w:tc>"#, ppr("TableText", None, rtl(text), None));
                c += cols_over;
            }
            out.push_str("</w:tr>");
        }
        // A paragraph between a table and what follows (two tables in a row would merge).
        out.push_str("</w:tbl><w:p/>");
    }

    /// A figure's region drawn, as an inline picture the text's width at most.
    fn figure(&mut self, doc: &Document, page: usize, rect: Rect, alt: &str, cancel: &CancelToken) -> Result<Option<String>> {
        let (wpt, hpt) = (rect.width(), rect.height());
        if wpt < 1.0 || hpt < 1.0 {
            return Ok(None);
        }
        let scale = FIGURE_SCALE.min(FIGURE_MAX_PX / wpt.max(hpt));
        let region = PixelRect::new((rect.x0 * scale).max(0.0) as u32, (rect.y0 * scale).max(0.0) as u32, ((wpt * scale).round() as u32).max(1), ((hpt * scale).round() as u32).max(1));
        // Drawn directly: a page's display list would be kept for one figure (progit's 186 took
        // 585 MB with them, 255 MB without).
        let bmp = match doc.render(&RenderRequest { region: Some(region), display_list: false, ..RenderRequest::page(page, scale) }, cancel) {
            Ok(b) => b,
            Err(e) if e.kind == ErrorKind::Cancelled => return Err(e),
            // A figure that won't draw is left out, as an image that won't save is.
            Err(_) => return Ok(None),
        };
        let rgb: Vec<u8> = bmp.data.as_chunks::<4>().0.iter().flat_map(|p| [p[0], p[1], p[2]]).collect();
        let Ok(png) = png_rgb(bmp.width, bmp.height, &rgb) else { return Ok(None) };
        let k = self.media.len() + 1;
        self.media.push((format!("image{k}.png"), png));
        // Its size on the page, narrowed to the text's width.
        let fit = (self.width / wpt).min(1.0);
        let (cx, cy) = ((wpt * fit * EMU).round() as u64, (hpt * fit * EMU).round() as u64);
        let alt = esc(alt);
        Ok(Some(format!(
            r#"<w:r><w:drawing><wp:inline distT="0" distB="0" distL="0" distR="0"><wp:extent cx="{cx}" cy="{cy}"/><wp:docPr id="{k}" name="Figure {k}" descr="{alt}"/><wp:cNvGraphicFramePr><a:graphicFrameLocks noChangeAspect="1"/></wp:cNvGraphicFramePr><a:graphic><a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/picture"><pic:pic><pic:nvPicPr><pic:cNvPr id="{k}" name="image{k}.png" descr="{alt}"/><pic:cNvPicPr/></pic:nvPicPr><pic:blipFill><a:blip r:embed="rIdM{k}"/><a:stretch><a:fillRect/></a:stretch></pic:blipFill><pic:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="{cx}" cy="{cy}"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></pic:spPr></pic:pic></a:graphicData></a:graphic></wp:inline></w:drawing></w:r>"#
        )))
    }
}

fn png_rgb(w: u32, h: u32, rgb: &[u8]) -> std::result::Result<Vec<u8>, png::EncodingError> {
    let mut out = Vec::new();
    let mut e = png::Encoder::new(&mut out, w, h);
    e.set_color(png::ColorType::Rgb);
    e.set_depth(png::BitDepth::Eight);
    e.set_compression(png::Compression::Fast);
    let mut wr = e.write_header()?;
    wr.write_image_data(rgb)?;
    wr.finish()?;
    Ok(out)
}

/// A paragraph's properties: its style, its list (depth, numbering instance), right to left, its
/// alignment.
fn ppr(style: &str, list: Option<(u8, usize)>, rtl: bool, jc: Option<&str>) -> String {
    let mut s = format!(r#"<w:pPr><w:pStyle w:val="{style}"/>"#);
    if let Some((depth, id)) = list {
        let _ = write!(s, r#"<w:numPr><w:ilvl w:val="{}"/><w:numId w:val="{id}"/></w:numPr>"#, depth.min(8));
    }
    if rtl {
        s.push_str("<w:bidi/>");
    }
    if let Some(j) = jc {
        let _ = write!(s, r#"<w:jc w:val="{j}"/>"#);
    }
    s.push_str("</w:pPr>");
    s
}

/// A run of `text` with properties `rpr` (tabs and line breaks as Word's own).
fn run(text: &str, rpr: &str, rtl: bool) -> String {
    let rpr = if rtl { format!("{rpr}<w:rtl/>") } else { rpr.to_string() };
    let mut out = format!("<w:r>{}", if rpr.is_empty() { String::new() } else { format!("<w:rPr>{rpr}</w:rPr>") });
    for (k, line) in text.split('\n').enumerate() {
        if k > 0 {
            out.push_str("<w:br/>");
        }
        for (j, part) in line.split('\t').enumerate() {
            if j > 0 {
                out.push_str("<w:tab/>");
            }
            if !part.is_empty() {
                let _ = write!(out, r#"<w:t xml:space="preserve">{}</w:t>"#, esc(part));
            }
        }
    }
    out.push_str("</w:r>");
    out
}

/// Text for XML: markup escaped, and characters XML can't hold left out (a stray control
/// character in a PDF's text would make Word call the file damaged).
fn esc(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\t' | '\n' | '\r' => out.push(c),
            c if (c as u32) < 0x20 || matches!(c as u32, 0xFFFE | 0xFFFF | 0xD800..=0xDFFF) => {}
            c => out.push(c),
        }
    }
    out
}

/// Mostly right-to-left letters (Arabic, Hebrew): the paragraph reads right to left.
fn rtl(text: &str) -> bool {
    let (mut r, mut l) = (0, 0);
    for c in text.chars().filter(|c| c.is_alphabetic()) {
        if is_rtl(c) { r += 1 } else { l += 1 }
    }
    r > l
}

/// A link target a document may keep: http, https or mailto (as Markdown's).
fn safe_link(u: &str) -> bool {
    let lower = u.to_ascii_lowercase();
    ["http://", "https://", "mailto:"].iter().any(|s| lower.starts_with(s) && lower.len() > s.len()) && !u.chars().any(|c| c.is_control())
}

/// A PDF date (`D:YYYYMMDDHHmmSS` and an offset) as W3CDTF, when it reads as one.
fn w3c(pdf: &str) -> Option<String> {
    let s = pdf.trim().strip_prefix("D:").unwrap_or(pdf.trim());
    let d: String = s.chars().take_while(char::is_ascii_digit).collect();
    if d.len() < 8 {
        return None;
    }
    let part = |a: usize, b: usize, or: &str| d.get(a..b).map(str::to_string).unwrap_or_else(|| or.to_string());
    let rest = &s[d.len()..];
    let zone = match rest.chars().next() {
        Some(sign @ ('+' | '-')) => {
            let z: String = rest[1..].chars().filter(char::is_ascii_digit).collect();
            (z.len() >= 2).then(|| format!("{sign}{}:{}", &z[..2], z.get(2..4).unwrap_or("00")))?
        }
        _ => "Z".into(),
    };
    let (y, mo, da) = (part(0, 4, "0000"), part(4, 6, "01"), part(6, 8, "01"));
    if !(1..=12).contains(&mo.parse::<u32>().ok()?) || !(1..=31).contains(&da.parse::<u32>().ok()?) {
        return None;
    }
    Some(format!("{y}-{mo}-{da}T{}:{}:{}{zone}", part(8, 10, "00"), part(10, 12, "00"), part(12, 14, "00")))
}

/// A logo in the header or footer: the page it's drawn from, its place there, its alignment.
type Logo = (usize, Rect, &'static str);

/// The running heads and feet the flow leaves out, as Word's header and footer: the lines most
/// pages repeat (digits aside), as the first page with them sets them, top and bottom. A row is a
/// paragraph, its parts at the left, centre or right as on the page; a number rising with the page
/// is a PAGE field, the page count beside it NUMPAGES. None for a band nothing repeats in.
fn furniture(doc: &Document, flow: &Flow, width: f32) -> ([Option<String>; 2], [Vec<Logo>; 2]) {
    // The lines left out: page, box, text, size (vertical text, boxless, is in no band).
    let mut lines: Vec<(usize, Rect, String, f32)> = Vec::new();
    for s in flow.left_out.iter().filter(|s| s.rect.width() > 0.0) {
        let Ok(tp) = doc.text_page(s.page) else { continue };
        let text = tp.text_range(s.chars.clone());
        let size = tp.chars.get(s.chars.start).map_or(10.0, |c| c.size);
        match lines.last_mut() {
            Some(l) if l.0 == s.page && l.1 == s.rect => l.2.push_str(&text),
            _ => lines.push((s.page, s.rect, text, size)),
        }
    }
    let key = |t: &str| t.chars().filter(|c| !c.is_whitespace()).map(|c| if c.is_ascii_digit() { '#' } else { c.to_ascii_lowercase() }).collect::<String>();
    let n = flow.pages.len();
    let need = if n == 1 { 1 } else { n.div_ceil(2).max(2) };
    let numbers = |t: &str| {
        let mut v: Vec<(usize, usize)> = Vec::new();
        for (i, c) in t.char_indices() {
            match v.last_mut() {
                Some(r) if c.is_ascii_digit() && r.1 == i => r.1 = i + 1,
                _ if c.is_ascii_digit() => v.push((i, i + 1)),
                _ => {}
            }
        }
        v
    };
    let mut bands = [None, None];
    let mut logos: [Vec<Logo>; 2] = Default::default();
    for (b, band) in bands.iter_mut().enumerate() {
        let bottom = |l: &(usize, Rect, String, f32)| doc.page_size(l.0).is_ok_and(|p| l.1.center().y > p.h / 2.0);
        let mut groups: Vec<(String, Vec<usize>)> = Vec::new();
        for (i, l) in lines.iter().enumerate().filter(|(_, l)| bottom(l) == (b == 1) && !l.2.trim().is_empty()) {
            let k = key(&l.2);
            match groups.iter_mut().find(|g| g.0 == k) {
                Some(g) if !g.1.iter().any(|&j| lines[j].0 == l.0) => g.1.push(i),
                Some(_) => {}
                None => groups.push((k, vec![i])),
            }
        }
        groups.retain(|g| g.1.len() >= need);
        if groups.is_empty() {
            continue;
        }
        // The header's logos: small images (no figure takes them) beside its lines on the first page
        // they're on, at one place on as many of the pages (up to twelve looked at) as its lines
        // are: a statement's letterhead. (A footer's are a magazine's page icons, drawn over the
        // cover's dark band its first page has.)
        let p0 = lines[groups[0].1[0]].0;
        let (top, foot) = groups.iter().map(|g| &lines[g.1[0]]).filter(|l| l.0 == p0).fold((f32::MAX, f32::MIN), |(a, z), l| (a.min(l.1.y0), z.max(l.1.y1)));
        let pictures = |p: usize| doc.styled_page(p).map(|(_, c)| c.images.iter().map(|q| q.bbox()).collect::<Vec<Rect>>()).unwrap_or_default();
        let small: Vec<Rect> = pictures(p0).into_iter().filter(|r| (r.width() < 54.0 || r.height() < 54.0) && r.y1 > top - 0.5 * r.height() && r.y0 < foot + 0.5 * r.height()).collect();
        if b == 0 && !small.is_empty() {
            let looked: Vec<Vec<Rect>> = flow.pages.iter().take(12).map(|&p| pictures(p)).collect();
            let want = if looked.len() == 1 { 1 } else { looked.len().div_ceil(2).max(2) };
            let page_w = width + 2.0 * MARGIN;
            for r in small {
                let here = |o: &Rect| (o.x0 - r.x0).abs() <= 2.0 && (o.y0 - r.y0).abs() <= 2.0 && (o.x1 - r.x1).abs() <= 2.0 && (o.y1 - r.y1).abs() <= 2.0;
                if looked.iter().filter(|rs| rs.iter().any(here)).count() >= want {
                    let jc = if r.center().x < 0.4 * page_w { "left" } else if r.center().x > 0.6 * page_w { "right" } else { "center" };
                    logos[b].push((p0, r, jc));
                }
            }
        }
        // Each kept line's runs: its first occurrence's text, a number every occurrence has as
        // its page's own a PAGE field, one that is the page count there NUMPAGES.
        let mut items: Vec<(Rect, String)> = Vec::new();
        for (_, occ) in &groups {
            let first = &lines[occ[0]];
            let rpr = format!(r#"<w:sz w:val="{0}"/><w:szCs w:val="{0}"/>"#, (first.3 * 2.0).round().clamp(8.0, 48.0));
            let nums: Vec<Vec<u64>> = occ.iter().map(|&j| numbers(&lines[j].2).iter().map(|&(a, z)| lines[j].2[a..z].parse().unwrap_or(0)).collect()).collect();
            // Rising with the page (numbered from its first page or not: Word numbers its own).
            let offset = |k: usize, i: usize| nums[i].get(k).map(|&v| v as i64 - lines[occ[i]].0 as i64);
            let own = |k: usize| match occ.len() {
                1 => crate::doc::page_number(&first.2) && offset(k, 0) == Some(1),
                _ => offset(k, 0).is_some() && (1..occ.len()).all(|i| offset(k, i) == offset(k, 0)),
            };
            let pages = numbers(&first.2).iter().enumerate().any(|(k, _)| own(k));
            let (mut runs, mut at) = (String::new(), 0);
            for (k, &(a, z)) in numbers(&first.2).iter().enumerate() {
                let field = if own(k) {
                    "PAGE"
                } else if pages && nums.iter().all(|v| v.get(k) == Some(&(doc.page_count() as u64))) {
                    "NUMPAGES"
                } else {
                    continue;
                };
                runs.push_str(&run(&first.2[at..a], &rpr, false));
                let _ = write!(runs, r#"<w:fldSimple w:instr=" {field} ">{}</w:fldSimple>"#, run(&first.2[a..z], &rpr, false));
                at = z;
            }
            runs.push_str(&run(&first.2[at..], &rpr, false));
            items.push((first.1, runs));
        }
        items.sort_by(|a, c| a.0.y0.total_cmp(&c.0.y0).then(a.0.x0.total_cmp(&c.0.x0)));
        let page_w = width + 2.0 * MARGIN;
        let (centre, right) = ((width / 2.0 * TWIPS).round(), (width * TWIPS).round());
        let mut xml = String::new();
        let mut k = 0;
        while k < items.len() {
            let f = items[k].0;
            let row: Vec<&(Rect, String)> = items[k..].iter().take_while(|(r, _)| r.y1.min(f.y1) - r.y0.max(f.y0) > 0.5 * r.height().min(f.height())).collect();
            k += row.len();
            let slot = |r: &Rect| if r.center().x < 0.4 * page_w { 0 } else if r.center().x > 0.6 * page_w { 2 } else { 1 };
            if let [(r, runs)] = row[..] {
                let _ = write!(xml, r#"<w:p><w:pPr><w:spacing w:after="0"/><w:jc w:val="{}"/></w:pPr>{runs}</w:p>"#, ["left", "center", "right"][slot(r)]);
                continue;
            }
            let _ = write!(xml, r#"<w:p><w:pPr><w:tabs><w:tab w:val="center" w:pos="{centre}"/><w:tab w:val="right" w:pos="{right}"/></w:tabs><w:spacing w:after="0"/></w:pPr>"#);
            let mut at = None;
            for (r, runs) in row {
                let s = slot(r);
                match at {
                    Some(a) if s <= a => xml.push_str(r#"<w:r><w:t xml:space="preserve"> </w:t></w:r>"#),
                    _ => xml.push_str(&"<w:r><w:tab/></w:r>".repeat(s - at.map_or(0, |a| a + 1) + usize::from(at.is_some()))),
                }
                at = Some(at.map_or(s, |a: usize| a.max(s)));
                xml.push_str(runs);
            }
            xml.push_str("</w:p>");
        }
        *band = Some(xml);
    }
    (bands, logos)
}

fn zip(w: &Writer, body: &str, info: &DocInfo, blocks: &[&Block], cancel: &CancelToken) -> Result<Vec<u8>> {
    let numbering = !w.nums.is_empty();
    let footnotes = !w.footnotes.is_empty();
    let mut types = String::from(r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Default Extension="png" ContentType="image/png"/><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/><Override PartName="/word/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.styles+xml"/><Override PartName="/word/settings.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.settings+xml"/><Override PartName="/docProps/core.xml" ContentType="application/vnd.openxmlformats-package.core-properties+xml"/>"#);
    let mut rels = format!(r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rIdStyles" Type="{REL}/styles" Target="styles.xml"/><Relationship Id="rIdSettings" Type="{REL}/settings" Target="settings.xml"/>"#);
    if numbering {
        types.push_str(r#"<Override PartName="/word/numbering.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.numbering+xml"/>"#);
        let _ = write!(rels, r#"<Relationship Id="rIdNumbering" Type="{REL}/numbering" Target="numbering.xml"/>"#);
    }
    if footnotes {
        types.push_str(r#"<Override PartName="/word/footnotes.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.footnotes+xml"/>"#);
        let _ = write!(rels, r#"<Relationship Id="rIdFootnotes" Type="{REL}/footnotes" Target="footnotes.xml"/>"#);
    }
    for (part, kind, id, have) in [("header1.xml", "header", "rIdHeader", w.header.is_some()), ("footer1.xml", "footer", "rIdFooter", w.footer.is_some())] {
        if have {
            let _ = write!(types, r#"<Override PartName="/word/{part}" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.{kind}+xml"/>"#);
            let _ = write!(rels, r#"<Relationship Id="{id}" Type="{REL}/{kind}" Target="{part}"/>"#);
        }
    }
    types.push_str("</Types>");
    for (k, u) in w.links.iter().enumerate() {
        let _ = write!(rels, r#"<Relationship Id="rIdL{}" Type="{REL}/hyperlink" Target="{}" TargetMode="External"/>"#, k + 1, esc(u));
    }
    for (k, (name, _)) in w.media.iter().enumerate() {
        let _ = write!(rels, r#"<Relationship Id="rIdM{}" Type="{REL}/image" Target="media/{name}"/>"#, k + 1);
    }
    rels.push_str("</Relationships>");

    let document = format!(r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:document {NS} {DRAWING}><w:body>{body}</w:body></w:document>"#);
    let settings = format!(r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:settings {NS}>{}<w:compat><w:compatSetting w:name="compatibilityMode" w:uri="http://schemas.microsoft.com/office/word" w:val="15"/></w:compat></w:settings>"#, if footnotes { r#"<w:footnotePr><w:footnote w:id="-1"/><w:footnote w:id="0"/></w:footnotePr>"# } else { "" });
    let title = info.title.clone().filter(|t| !t.trim().is_empty()).or_else(|| blocks.iter().find_map(|b| if let Block::Title(t) = b { Some(crate::model::plain(t)) } else { None }));
    let mut core = String::from(r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><cp:coreProperties xmlns:cp="http://schemas.openxmlformats.org/package/2006/metadata/core-properties" xmlns:dc="http://purl.org/dc/elements/1.1/" xmlns:dcterms="http://purl.org/dc/terms/" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance">"#);
    for (tag, v) in [("dc:title", &title), ("dc:subject", &info.subject), ("dc:creator", &info.author), ("cp:keywords", &info.keywords)] {
        if let Some(v) = v.as_deref().map(str::trim).filter(|v| !v.is_empty()) {
            let _ = write!(core, "<{tag}>{}</{tag}>", esc(v));
        }
    }
    for (tag, v) in [("dcterms:created", &info.creation_date), ("dcterms:modified", &info.modification_date)] {
        if let Some(d) = v.as_deref().and_then(w3c) {
            let _ = write!(core, r#"<{tag} xsi:type="dcterms:W3CDTF">{d}</{tag}>"#);
        }
    }
    core.push_str("</cp:coreProperties>");

    let mut parts: Vec<(&str, Vec<u8>)> = vec![
        ("[Content_Types].xml", types.into_bytes()),
        ("_rels/.rels", format!(r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="{REL}/officeDocument" Target="word/document.xml"/><Relationship Id="rId2" Type="http://schemas.openxmlformats.org/package/2006/relationships/metadata/core-properties" Target="docProps/core.xml"/></Relationships>"#).into_bytes()),
        ("docProps/core.xml", core.into_bytes()),
        ("word/document.xml", document.into_bytes()),
        ("word/_rels/document.xml.rels", rels.into_bytes()),
        ("word/styles.xml", styles(w.body).into_bytes()),
        ("word/settings.xml", settings.into_bytes()),
    ];
    if numbering {
        parts.push(("word/numbering.xml", numbering_xml(&w.nums).into_bytes()));
    }
    // The header's and footer's own relationships: the media (their logos are among it).
    let mut media_rels = String::from(r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">"#);
    for (k, (name, _)) in w.media.iter().enumerate() {
        let _ = write!(media_rels, r#"<Relationship Id="rIdM{}" Type="{REL}/image" Target="media/{name}"/>"#, k + 1);
    }
    media_rels.push_str("</Relationships>");
    for (part, rels, tag, x) in [("word/header1.xml", "word/_rels/header1.xml.rels", "hdr", &w.header), ("word/footer1.xml", "word/_rels/footer1.xml.rels", "ftr", &w.footer)] {
        if let Some(x) = x {
            parts.push((part, format!(r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:{tag} {NS} {DRAWING}>{x}</w:{tag}>"#).into_bytes()));
            if x.contains("r:embed=") {
                parts.push((rels, media_rels.clone().into_bytes()));
            }
        }
    }
    if footnotes {
        let mut f = format!(r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:footnotes {NS}><w:footnote w:type="separator" w:id="-1"><w:p><w:pPr><w:spacing w:after="0" w:line="240" w:lineRule="auto"/></w:pPr><w:r><w:separator/></w:r></w:p></w:footnote><w:footnote w:type="continuationSeparator" w:id="0"><w:p><w:pPr><w:spacing w:after="0" w:line="240" w:lineRule="auto"/></w:pPr><w:r><w:continuationSeparator/></w:r></w:p></w:footnote>"#);
        for (n, runs) in &w.footnotes {
            let _ = write!(f, r#"<w:footnote w:id="{n}"><w:p><w:pPr><w:pStyle w:val="FootnoteText"/></w:pPr><w:r><w:rPr><w:rStyle w:val="FootnoteReference"/></w:rPr><w:footnoteRef/></w:r><w:r><w:t xml:space="preserve"> </w:t></w:r>{runs}</w:p></w:footnote>"#);
        }
        f.push_str("</w:footnotes>");
        parts.push(("word/footnotes.xml", f.into_bytes()));
        if !w.note_links.is_empty() {
            let mut r = String::from(r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">"#);
            for (k, u) in w.note_links.iter().enumerate() {
                let _ = write!(r, r#"<Relationship Id="rIdL{}" Type="{REL}/hyperlink" Target="{}" TargetMode="External"/>"#, k + 1, esc(u));
            }
            r.push_str("</Relationships>");
            parts.push(("word/_rels/footnotes.xml.rels", r.into_bytes()));
        }
    }
    let io = |e: zip::result::ZipError| Error::new(ErrorKind::Io, e.to_string());
    let mut z = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let deflate = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
    let stored = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    // Compressing a long document's parts takes a while: not once cancelled.
    let go = || if cancel.is_cancelled() { Err(Error::cancelled()) } else { Ok(()) };
    for (name, bytes) in parts {
        go()?;
        z.start_file(name, deflate).map_err(io)?;
        z.write_all(&bytes)?;
    }
    for (name, bytes) in &w.media {
        go()?;
        z.start_file(format!("word/media/{name}"), stored).map_err(io)?;
        z.write_all(bytes)?;
    }
    Ok(z.finish().map_err(io)?.into_inner())
}

/// Bullets (abstract numbering 0) and decimals (1), nine levels each, and each list's own
/// instance (restarting at its first number).
fn numbering_xml(nums: &[(u8, u32)]) -> String {
    let mut s = format!(r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:numbering {NS}>"#);
    for abs in 0..2 {
        let _ = write!(s, r#"<w:abstractNum w:abstractNumId="{abs}"><w:multiLevelType w:val="hybridMultilevel"/>"#);
        for l in 0..9 {
            let (fmt, text) = if abs == 0 { ("bullet", ["•", "◦", "▪"][l % 3].to_string()) } else { ("decimal", format!("%{}.", l + 1)) };
            let ind = 720 * (l + 1);
            let _ = write!(s, r#"<w:lvl w:ilvl="{l}"><w:start w:val="1"/><w:numFmt w:val="{fmt}"/><w:lvlText w:val="{text}"/><w:lvlJc w:val="left"/><w:pPr><w:ind w:left="{ind}" w:hanging="360"/></w:pPr></w:lvl>"#);
        }
        s.push_str("</w:abstractNum>");
    }
    for (k, (abs, start)) in nums.iter().enumerate() {
        let _ = write!(s, r#"<w:num w:numId="{}"><w:abstractNumId w:val="{abs}"/><w:lvlOverride w:ilvl="0"><w:startOverride w:val="{start}"/></w:lvlOverride></w:num>"#, k + 1);
    }
    s.push_str("</w:numbering>");
    s
}

/// The document's body type, from a few of its pages' letters: the size most are set in (6 to 24
/// points), and a font Word, LibreOffice and Pages all have in its family: fixed pitch, serif
/// (Times, Garamond, TeX's Computer Modern...) or sans.
fn body_type(doc: &Document, pages: &[usize]) -> (f32, &'static str) {
    let step = (pages.len() / 6).max(1);
    let mut sizes: HashMap<i32, usize> = HashMap::new();
    let mut fonts: Vec<(i32, String, bool, usize)> = Vec::new();
    for &p in pages.iter().step_by(step).take(6) {
        let Ok((_, content)) = doc.styled_page(p) else { continue };
        for g in content.glyphs.iter().filter(|g| !g.invisible && g.text.chars().any(char::is_alphabetic)) {
            let s = (g.size * 2.0).round() as i32;
            *sizes.entry(s).or_default() += 1;
            let Some(f) = content.fonts.iter().find(|f| f.key == g.font) else { continue };
            match fonts.iter_mut().find(|(k, n, _, _)| *k == s && *n == f.name) {
                Some(e) => e.3 += 1,
                None => fonts.push((s, f.name.clone(), f.mono, 1)),
            }
        }
    }
    let Some((&body, _)) = sizes.iter().max_by_key(|(s, n)| (**n, -**s)) else { return (11.0, "Arial") };
    let (mut serif, mut sans, mut mono) = (0, 0, 0);
    for (_, name, fixed, n) in fonts.iter().filter(|f| (f.0 - body).abs() <= 1) {
        let l = name.to_lowercase();
        let tex_roman = l.starts_with("cm") && l[2..].starts_with(['r', 't', 'b', 's']) || l.starts_with("sfr") || l.starts_with("lmroman");
        // A name saying Sans or Serif outranks a fixed-pitch flag (generators set it on DejaVu Sans).
        if *fixed && !l.contains("sans") && !l.contains("serif") || l.contains("mono") || l.contains("courier") || l.contains("consol") {
            mono += n;
        } else if !l.contains("sans") && (tex_roman || ["serif", "times", "roman", "garamond", "georgia", "minion", "palatino", "cambria", "baskerville", "caslon", "bookman", "century", "charter", "utopia", "nimbusrom", "merriweather", "lora"].iter().any(|k| l.contains(k))) {
            serif += n;
        } else {
            sans += n;
        }
    }
    let font = if mono > serif.max(sans) { "Courier New" } else if serif > sans { "Times New Roman" } else { "Arial" };
    ((body as f32 / 2.0).clamp(6.0, 24.0), font)
}

/// The styles in the body's type: its font, and every size kept in proportion to Word's own at
/// an 11-point body.
fn styles(body: (f32, &str)) -> String {
    let mut s = STYLES.replace("{NS}", NS).replace("{FONT}", body.1);
    for n in [18, 19, 22, 24, 26, 30, 36, 52] {
        s = s.replace(&format!("{{S{n}}}"), &((n as f32 * body.0 / 11.0).round() as u32).max(2).to_string());
    }
    s
}

/// A cell's words as Word mustn't break them: a currency sign with the amount after it ("€ 399,00").
fn words(t: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for w in t.split_whitespace() {
        match out.last_mut() {
            Some(last) if matches!(last.as_str(), "€" | "$" | "£" | "¥") => *last = format!("{last} {w}"),
            _ => out.push(w.to_string()),
        }
    }
    out
}

/// A character's width in em, about as Arial sets it (a wide face: Times and most others fit).
fn em(c: char) -> f32 {
    match c {
        'M' | 'W' | 'm' | 'w' | '%' | '@' => 0.89,
        'i' | 'j' | 'l' | '.' | ',' | ':' | ';' | '\'' | '!' | '|' => 0.28,
        'f' | 't' | 'r' | 'I' | '-' | '(' | ')' | '[' | ']' | '/' => 0.33,
        'A'..='Z' => 0.7,
        'a'..='z' => 0.54,
        '0'..='9' | '$' | '€' | '£' => 0.556,
        c if crate::page::is_cjk(c) => 1.0,
        _ => 0.6,
    }
}

/// Word's built-in style ids (so Word shows them by their names in its own language, and the
/// navigation pane and contents read the headings), and a code style of our own.
const STYLES: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:styles {NS}><w:docDefaults><w:rPrDefault><w:rPr><w:rFonts w:ascii="{FONT}" w:hAnsi="{FONT}" w:cs="{FONT}"/><w:sz w:val="{S22}"/><w:szCs w:val="{S22}"/><w:lang w:val="en-US"/></w:rPr></w:rPrDefault><w:pPrDefault><w:pPr><w:spacing w:after="160" w:line="264" w:lineRule="auto"/></w:pPr></w:pPrDefault></w:docDefaults><w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:name w:val="Normal"/><w:qFormat/></w:style><w:style w:type="character" w:default="1" w:styleId="DefaultParagraphFont"><w:name w:val="Default Paragraph Font"/><w:uiPriority w:val="1"/><w:semiHidden/><w:unhideWhenUsed/></w:style><w:style w:type="table" w:default="1" w:styleId="TableNormal"><w:name w:val="Normal Table"/><w:uiPriority w:val="99"/><w:semiHidden/><w:unhideWhenUsed/><w:tblPr><w:tblInd w:w="0" w:type="dxa"/><w:tblCellMar><w:top w:w="0" w:type="dxa"/><w:left w:w="108" w:type="dxa"/><w:bottom w:w="0" w:type="dxa"/><w:right w:w="108" w:type="dxa"/></w:tblCellMar></w:tblPr></w:style><w:style w:type="paragraph" w:styleId="Title"><w:name w:val="Title"/><w:basedOn w:val="Normal"/><w:next w:val="Normal"/><w:uiPriority w:val="10"/><w:qFormat/><w:pPr><w:keepNext/><w:spacing w:after="240"/><w:outlineLvl w:val="0"/></w:pPr><w:rPr><w:sz w:val="{S52}"/><w:szCs w:val="{S52}"/></w:rPr></w:style><w:style w:type="paragraph" w:styleId="Heading1"><w:name w:val="heading 1"/><w:basedOn w:val="Normal"/><w:next w:val="Normal"/><w:uiPriority w:val="9"/><w:qFormat/><w:pPr><w:keepNext/><w:keepLines/><w:spacing w:before="360" w:after="120"/><w:outlineLvl w:val="0"/></w:pPr><w:rPr><w:b/><w:bCs/><w:sz w:val="{S36}"/><w:szCs w:val="{S36}"/></w:rPr></w:style><w:style w:type="paragraph" w:styleId="Heading2"><w:name w:val="heading 2"/><w:basedOn w:val="Normal"/><w:next w:val="Normal"/><w:uiPriority w:val="9"/><w:unhideWhenUsed/><w:qFormat/><w:pPr><w:keepNext/><w:keepLines/><w:spacing w:before="280" w:after="100"/><w:outlineLvl w:val="1"/></w:pPr><w:rPr><w:b/><w:bCs/><w:sz w:val="{S30}"/><w:szCs w:val="{S30}"/></w:rPr></w:style><w:style w:type="paragraph" w:styleId="Heading3"><w:name w:val="heading 3"/><w:basedOn w:val="Normal"/><w:next w:val="Normal"/><w:uiPriority w:val="9"/><w:unhideWhenUsed/><w:qFormat/><w:pPr><w:keepNext/><w:keepLines/><w:spacing w:before="240" w:after="80"/><w:outlineLvl w:val="2"/></w:pPr><w:rPr><w:b/><w:bCs/><w:sz w:val="{S26}"/><w:szCs w:val="{S26}"/></w:rPr></w:style><w:style w:type="paragraph" w:styleId="Heading4"><w:name w:val="heading 4"/><w:basedOn w:val="Normal"/><w:next w:val="Normal"/><w:uiPriority w:val="9"/><w:unhideWhenUsed/><w:qFormat/><w:pPr><w:keepNext/><w:keepLines/><w:spacing w:before="200" w:after="60"/><w:outlineLvl w:val="3"/></w:pPr><w:rPr><w:b/><w:bCs/><w:i/><w:iCs/><w:sz w:val="{S24}"/><w:szCs w:val="{S24}"/></w:rPr></w:style><w:style w:type="paragraph" w:styleId="Heading5"><w:name w:val="heading 5"/><w:basedOn w:val="Normal"/><w:next w:val="Normal"/><w:uiPriority w:val="9"/><w:unhideWhenUsed/><w:qFormat/><w:pPr><w:keepNext/><w:keepLines/><w:spacing w:before="200" w:after="40"/><w:outlineLvl w:val="4"/></w:pPr><w:rPr><w:b/><w:bCs/></w:rPr></w:style><w:style w:type="paragraph" w:styleId="Heading6"><w:name w:val="heading 6"/><w:basedOn w:val="Normal"/><w:next w:val="Normal"/><w:uiPriority w:val="9"/><w:unhideWhenUsed/><w:qFormat/><w:pPr><w:keepNext/><w:keepLines/><w:spacing w:before="200" w:after="40"/><w:outlineLvl w:val="5"/></w:pPr><w:rPr><w:i/><w:iCs/></w:rPr></w:style><w:style w:type="paragraph" w:styleId="Caption"><w:name w:val="caption"/><w:basedOn w:val="Normal"/><w:next w:val="Normal"/><w:uiPriority w:val="35"/><w:unhideWhenUsed/><w:qFormat/><w:rPr><w:i/><w:iCs/><w:sz w:val="{S18}"/><w:szCs w:val="{S18}"/></w:rPr></w:style><w:style w:type="paragraph" w:styleId="ListParagraph"><w:name w:val="List Paragraph"/><w:basedOn w:val="Normal"/><w:uiPriority w:val="34"/><w:qFormat/><w:pPr><w:spacing w:after="60"/><w:ind w:left="720"/><w:contextualSpacing/></w:pPr></w:style><w:style w:type="paragraph" w:customStyle="1" w:styleId="Code"><w:name w:val="Code"/><w:basedOn w:val="Normal"/><w:link w:val="CodeChar"/><w:qFormat/><w:pPr><w:spacing w:after="160" w:line="240" w:lineRule="auto"/></w:pPr><w:rPr><w:rFonts w:ascii="Consolas" w:hAnsi="Consolas" w:cs="Courier New"/><w:sz w:val="{S19}"/><w:szCs w:val="{S19}"/></w:rPr></w:style><w:style w:type="character" w:customStyle="1" w:styleId="CodeChar"><w:name w:val="Code Char"/><w:link w:val="Code"/><w:rPr><w:rFonts w:ascii="Consolas" w:hAnsi="Consolas" w:cs="Courier New"/></w:rPr></w:style><w:style w:type="paragraph" w:customStyle="1" w:styleId="TableText"><w:name w:val="Table Text"/><w:basedOn w:val="Normal"/><w:qFormat/><w:pPr><w:spacing w:after="0" w:line="240" w:lineRule="auto"/></w:pPr></w:style><w:style w:type="character" w:styleId="Hyperlink"><w:name w:val="Hyperlink"/><w:basedOn w:val="DefaultParagraphFont"/><w:uiPriority w:val="99"/><w:unhideWhenUsed/><w:rPr><w:color w:val="0563C1"/><w:u w:val="single"/></w:rPr></w:style><w:style w:type="paragraph" w:styleId="FootnoteText"><w:name w:val="footnote text"/><w:basedOn w:val="Normal"/><w:uiPriority w:val="99"/><w:unhideWhenUsed/><w:pPr><w:spacing w:after="0" w:line="240" w:lineRule="auto"/></w:pPr><w:rPr><w:sz w:val="{S18}"/><w:szCs w:val="{S18}"/></w:rPr></w:style><w:style w:type="character" w:styleId="FootnoteReference"><w:name w:val="footnote reference"/><w:basedOn w:val="DefaultParagraphFont"/><w:uiPriority w:val="99"/><w:unhideWhenUsed/><w:rPr><w:vertAlign w:val="superscript"/></w:rPr></w:style><w:style w:type="table" w:styleId="TableGrid"><w:name w:val="Table Grid"/><w:basedOn w:val="TableNormal"/><w:uiPriority w:val="39"/><w:tblPr><w:tblBorders><w:top w:val="single" w:sz="4" w:space="0" w:color="auto"/><w:left w:val="single" w:sz="4" w:space="0" w:color="auto"/><w:bottom w:val="single" w:sz="4" w:space="0" w:color="auto"/><w:right w:val="single" w:sz="4" w:space="0" w:color="auto"/><w:insideH w:val="single" w:sz="4" w:space="0" w:color="auto"/><w:insideV w:val="single" w:sz="4" w:space="0" w:color="auto"/></w:tblBorders></w:tblPr></w:style></w:styles>"#;
