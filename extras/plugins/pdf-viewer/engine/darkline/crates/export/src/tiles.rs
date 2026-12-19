//! Reading layout every reading view draws alike (the desktop, iOS and Android): which figures it
//! sets together as one gallery of tiles with their captions (`figure_runs`, a flow's `runs`),
//! and how a gallery's pictures pack into rows across the column (`justify`). A table's cells are
//! `table_cells` (copy.rs). Measuring text stays each view's.

use crate::{Block, FlowBlock};

/// Figures a reading view sets together as one gallery: two or more with no words between them
/// (a page's start between two leaves the run whole). A caption between two figures is the
/// first's; one after the last is the last's when another had its own, else theirs together.
#[derive(Clone, Debug, PartialEq)]
pub struct FigureRun {
    /// Each figure's block and its own caption's (indices into the flow's `blocks`).
    pub figures: Vec<(usize, Option<usize>)>,
    /// A caption under them all.
    pub shared: Option<usize>,
    /// The words around it read right to left (after it, else before it): its tiles start at
    /// the right.
    pub rtl: bool,
}

fn figure(b: &FlowBlock) -> bool {
    matches!(b.block, Block::Figure { .. }) && b.region.is_some()
}

fn caption(b: &FlowBlock) -> bool {
    matches!(b.block, Block::Caption(_))
}

fn page(b: &FlowBlock) -> bool {
    matches!(b.block, Block::Page { .. })
}

/// The flow's figure runs, in order.
pub fn figure_runs(blocks: &[FlowBlock]) -> Vec<FigureRun> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < blocks.len() {
        if !figure(&blocks[i]) {
            i += 1;
            continue;
        }
        let (run, end) = run_from(blocks, i);
        if run.figures.len() >= 2 {
            out.push(FigureRun { rtl: rtl_near(blocks, i), ..run });
        }
        i = end.max(i + 1);
    }
    out
}

/// The run that starts at figure `i` (`rtl` not yet known), and the block after it.
fn run_from(blocks: &[FlowBlock], i: usize) -> (FigureRun, usize) {
    let at = |j: usize, f: fn(&FlowBlock) -> bool| blocks.get(j).is_some_and(f);
    let mut figures: Vec<(usize, Option<usize>)> = Vec::new();
    let mut j = i;
    loop {
        if !figures.is_empty() && at(j, page) && at(j + 1, figure) {
            j += 1;
        }
        if !at(j, figure) {
            break;
        }
        let f = j;
        j += 1;
        if at(j, caption) && at(j + 1, figure) {
            figures.push((f, Some(j)));
            j += 1;
        } else {
            figures.push((f, None));
        }
    }
    let mut shared = None;
    if at(j, caption) && !figures.is_empty() {
        match figures.iter().any(|f| f.1.is_some()) {
            true => figures.last_mut().expect("a figure").1 = Some(j),
            false => shared = Some(j),
        }
        j += 1;
    }
    (FigureRun { figures, shared, rtl: false }, j)
}

/// Whether the words around block `i` read right to left: the first after it, else before it
/// (a figure's own text is its alt, "Figure", whatever the language).
fn rtl_near(blocks: &[FlowBlock], i: usize) -> bool {
    let words = |b: &&FlowBlock| !figure(b) && !page(b) && !crate::copy::pieces(&b.block).iter().all(|p| p.text.trim().is_empty());
    let near = blocks[i..].iter().find(words).or_else(|| blocks[..i].iter().rev().find(words));
    near.is_some_and(|b| crate::tables::first_strong_rtl(crate::copy::pieces(&b.block).iter().map(|p| &p.text)))
}

/// Rows of tiles for pictures of these shapes (width over height): each row fills `width` (less
/// `gap` between tiles) near `height`, breaking where the row's height comes closest to it, as
/// Google Photos and Flickr set a gallery. The last row fills too unless that would take it past
/// half again `height`. Each row's pictures (a range of `aspects`) with whether it fills.
pub fn justify(aspects: &[f32], width: f32, height: f32, gap: f32) -> Vec<(std::ops::Range<usize>, bool)> {
    let tall = |sum: f32, n: usize| (width - gap * n.saturating_sub(1) as f32) / sum.max(1e-3);
    let mut out = Vec::new();
    let (mut start, mut sum) = (0, 0.0);
    for (k, a) in aspects.iter().enumerate() {
        let n = k + 1 - start;
        if (sum + a) * height + gap * ((n - 1) as f32) < width {
            sum += a;
            continue;
        }
        // Full with it: end the row with it, or before it when that comes nearer the height.
        let (with, without) = (tall(sum + a, n), tall(sum, n - 1));
        if n > 1 && without / height < height / with {
            out.push((start..k, true));
            (start, sum) = (k, *a);
            if a * height >= width {
                out.push((k..k + 1, true));
                (start, sum) = (k + 1, 0.0);
            }
        } else {
            out.push((start..k + 1, true));
            (start, sum) = (k + 1, 0.0);
        }
    }
    if start < aspects.len() {
        out.push((start..aspects.len(), tall(sum, aspects.len() - start) <= height * 1.5));
    }
    out
}
