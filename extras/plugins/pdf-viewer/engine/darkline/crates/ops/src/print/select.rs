//! Which pages a job prints, in which order: a page list, the current page, odd or even,
//! reversed. Where the platform's print path does one of these itself (macOS; CUPS does odd,
//! even and reverse on Linux), the app leaves it out here, so nothing is applied twice.

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Subset {
    #[default]
    All,
    /// The 1st, 3rd, 5th … page printed (of those chosen), as CUPS's `page-set`: for printing
    /// the fronts and then the backs by hand.
    Odd,
    Even,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PageSet {
    /// 0-based pages in the order given (`reader_core::parse_page_range` reads `1-3,5`);
    /// `None` is every page.
    pub pages: Option<Vec<usize>>,
    /// Only this page (0-based); wins over `pages`.
    pub current: Option<usize>,
    pub subset: Subset,
    pub reverse: bool,
}

/// The 0-based pages of a document of `count` pages that `set` prints, in print order. Pages
/// past the end are left out.
pub fn select(count: usize, set: &PageSet) -> Vec<usize> {
    let mut pages: Vec<usize> = match (set.current, &set.pages) {
        (Some(c), _) => vec![c],
        (None, Some(p)) => p.clone(),
        (None, None) => (0..count).collect(),
    };
    pages.retain(|&p| p < count);
    match set.subset {
        Subset::All => {}
        Subset::Odd => pages = pages.into_iter().step_by(2).collect(),
        Subset::Even => pages = pages.into_iter().skip(1).step_by(2).collect(),
    }
    if set.reverse {
        pages.reverse();
    }
    pages
}
