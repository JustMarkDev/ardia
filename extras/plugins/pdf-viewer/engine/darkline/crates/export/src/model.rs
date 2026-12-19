//! The document model the writers share: blocks in reading order, with inline styled text.

/// Where a link goes.
#[derive(Clone, Debug, PartialEq)]
pub enum Link {
    Uri(String),
    /// A page (0-based) and the destination's top there.
    Page(usize, Option<f32>),
}

/// A run of text set alike.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Span {
    pub text: String,
    pub bold: bool,
    pub italic: bool,
    /// Set in a fixed-pitch font, inside running text.
    pub code: bool,
    /// Raised and smaller than its line (a footnote mark, an exponent).
    pub sup: bool,
    pub link: Option<Link>,
    /// A reference to footnote `n` (`Block::Footnote`), in place of the mark.
    pub note: Option<u32>,
}

impl Span {
    pub fn plain(text: impl Into<String>) -> Self {
        Self { text: text.into(), ..Default::default() }
    }
    pub(crate) fn same_style(&self, o: &Span) -> bool {
        self.bold == o.bold && self.italic == o.italic && self.code == o.code && self.sup == o.sup && self.link == o.link && self.note.is_none() && o.note.is_none()
    }
}

/// Inline text: spans in order.
pub type Inline = Vec<Span>;

/// The plain text of inline text.
pub fn plain(inline: &[Span]) -> String {
    inline.iter().map(|s| s.text.as_str()).collect()
}

/// How a table was found.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, schemars::JsonSchema))]
#[cfg_attr(feature = "serde", serde(rename_all = "snake_case"))]
pub enum TableMethod {
    /// Ruled: cells from horizontal and vertical lines.
    Lattice,
    /// Horizontal rules only (booktabs): rows from baselines, columns from alignment.
    Hybrid,
    /// No rules: columns from text alignment.
    Stream,
}

/// Where a block is on the pages: one of its lines (its page, 0-based, its box in page points from
/// the top-left, and its characters in the page's text), or a figure's or table's text in its region.
#[derive(Clone, Debug, PartialEq)]
pub struct Source {
    pub page: usize,
    pub rect: reader_core::Rect,
    pub chars: std::ops::Range<usize>,
}

/// A table cell over several rows or columns: its top-left cell (its text there) and how many it
/// covers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CellSpan {
    pub row: usize,
    pub col: usize,
    pub rows: usize,
    pub cols: usize,
}

/// A block of the document, in reading order.
#[derive(Clone, Debug, PartialEq)]
pub enum Block {
    /// The document's title (`# Title`).
    Title(Inline),
    Heading { level: u8, text: Inline },
    Para(Inline),
    /// Items with their depth (0 = top) and marker (`None` for a bullet, else the number).
    List { ordered: bool, items: Vec<(u8, Option<u32>, Inline)> },
    /// Lines of code, indentation kept.
    Code(Vec<String>),
    /// Its cells by row (a cell under a span empty); its cells over several rows or columns (none
    /// read: a plain grid), and each column's share of its width (measured between a ruled
    /// table's rules; empty otherwise: where text starts doesn't tell a column's width).
    Table { rows: Vec<Vec<String>>, header_rows: usize, method: TableMethod, spans: Vec<CellSpan>, widths: Vec<f32> },
    /// An image (its file, relative to the output, when saved) and its caption's start.
    Figure { path: Option<String>, alt: String },
    Caption(Inline),
    /// A footnote: its number (unique in the document; `Span::note` refers to it), its mark on
    /// the page, and its text.
    Footnote { n: u32, mark: String, text: Inline, referenced: bool },
    /// Before the first block of a page (0-based), when page markers are on; `empty` when the page has no text;
    /// `reflows` false when its text is mostly a form's, to read and fill as the page.
    Page { page: usize, empty: bool, reflows: bool },
}
