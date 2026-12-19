//! Where a page goes on a sheet of paper: one function for every platform that lays pages out
//! itself (the macOS print view, the Linux and later Android print-ready PDFs, the Windows
//! drawing), so "fit" and "actual size" mean the same everywhere.

/// How a page is scaled onto the paper.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Scale {
    /// Pages that fit the paper print at their size; larger ones shrink to the printable area
    /// (the default: forms and labels keep their size, nothing is cut).
    Shrink,
    /// Every page scaled up or down to the printable area.
    Fit,
    /// Every page at its size, centred on the paper; what is past the paper is cut.
    Actual,
    /// Every page at this percentage of its size, centred on the paper.
    Percent(f64),
}

/// A sheet of paper: its size and the margins the printer can't print in, in points.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sheet {
    pub width: f64,
    pub height: f64,
    /// Left, top, right, bottom.
    pub margins: [f64; 4],
    pub scale: Scale,
    /// Turn pages whose orientation differs from the paper's a quarter turn, always the same way
    /// (counter-clockwise, as IPP's `landscape`), so two-sided printing keeps its edge.
    pub auto_rotate: bool,
}

impl Sheet {
    pub fn new(width: f64, height: f64) -> Sheet {
        Sheet { width, height, margins: [0.0; 4], scale: Scale::Shrink, auto_rotate: true }
    }

    /// The paper named `name` (`a4`, `letter`, …), portrait, in points.
    pub fn paper(name: &str) -> Option<(f64, f64)> {
        let mm = |w: f64, h: f64| Some((w * 72.0 / 25.4, h * 72.0 / 25.4));
        match name.to_ascii_lowercase().as_str() {
            "a3" => mm(297.0, 420.0),
            "a4" => mm(210.0, 297.0),
            "a5" => mm(148.0, 210.0),
            "b5" => mm(176.0, 250.0),
            "letter" => Some((612.0, 792.0)),
            "legal" => Some((612.0, 1008.0)),
            "tabloid" | "ledger" => Some((792.0, 1224.0)),
            _ => None,
        }
    }

    /// The printable area: x, y, width, height, from the paper's bottom-left.
    pub fn printable(&self) -> [f64; 4] {
        let [l, t, r, b] = self.margins.map(|m| m.max(0.0));
        let w = (self.width - l - r).max(1.0);
        let h = (self.height - t - b).max(1.0);
        [l, b, w, h]
    }
}

/// Where a page lands on a sheet.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Placement {
    pub scale: f64,
    /// Turned a quarter counter-clockwise (its top to the paper's left edge).
    pub rotated: bool,
    /// The placed page: x, y, width, height on the sheet (points from the bottom-left).
    pub rect: [f64; 4],
}

impl Placement {
    /// From the page (points from its displayed bottom-left, y up) to the sheet (the same):
    /// `[a b c d e f]` as PDF's `cm` and CoreGraphics take it.
    pub fn matrix(&self) -> [f64; 6] {
        let s = self.scale;
        let [x, y, w, _] = self.rect;
        if self.rotated { [0.0, s, -s, 0.0, x + w, y] } else { [s, 0.0, 0.0, s, x, y] }
    }
}

/// Place a page of `page` points (width, height as displayed) on `sheet`.
pub fn place(page: (f64, f64), sheet: &Sheet) -> Placement {
    let (pw, ph) = (page.0.max(1e-3), page.1.max(1e-3));
    let [ax, ay, aw, ah] = sheet.printable();
    let differs = |w: f64, h: f64| (w - h).abs() > 0.5;
    let rotated = sheet.auto_rotate && differs(pw, ph) && differs(sheet.width, sheet.height) && (pw > ph) != (sheet.width > sheet.height);
    let (w, h) = if rotated { (ph, pw) } else { (pw, ph) };
    let fit = (aw / w).min(ah / h);
    // Half a point of slack: a page "the size of the paper" often isn't to the last decimal.
    let fits_paper = w <= sheet.width + 0.5 && h <= sheet.height + 0.5;
    let (scale, in_area) = match sheet.scale {
        Scale::Fit => (fit, true),
        Scale::Shrink if fits_paper => (1.0, false),
        Scale::Shrink => (fit.min(1.0), true),
        Scale::Actual => (1.0, false),
        Scale::Percent(p) => ((p / 100.0).clamp(0.01, 100.0), false),
    };
    // Scaled to the printable area: centred in it. At its own size: centred on the paper, so a
    // page the size of the paper lands exactly on it whatever the margins.
    let (cx, cy) = if in_area { (ax + aw / 2.0, ay + ah / 2.0) } else { (sheet.width / 2.0, sheet.height / 2.0) };
    let (sw, sh) = (w * scale, h * scale);
    Placement { scale, rotated, rect: [cx - sw / 2.0, cy - sh / 2.0, sw, sh] }
}
