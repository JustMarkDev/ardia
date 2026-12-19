//! A flow as JSON (`reader.flow/1`): what `reader_flow` returns and `darkline export --to json`
//! writes. Pages are 1-based, as in every `reader.*` schema; points from the page's top-left. At
//! the root, `body_size`: the document's body text size in points (left out when it has no text),
//! so a reader draws a page's figure or table at the scale its own text has to the page's; `runs`,
//! the figures a reading view sets together as galleries (`figure_runs`): each `figures` entry is
//! `[block, its own caption's block or null]` (indices into `blocks`), with `shared` (a caption
//! under them all, or null) and `rtl` (its tiles start at the right); left out when there are
//! none. A table's `kept` and `cells` are its grid as a reading view sets it (`table_cells`).

use crate::{Block, FigureRef, Flow, Link, Source, Span};
use reader_core::Rect;
use serde_json::{Map, Value, json};

fn r2(x: f32) -> f64 {
    (x as f64 * 100.0).round() / 100.0
}

fn rect(r: &Rect) -> Value {
    json!([r2(r.x0), r2(r.y0), r2(r.x1), r2(r.y1)])
}

fn spans(s: &[Span]) -> Value {
    Value::Array(
        s.iter()
            .map(|s| {
                let mut o = Map::new();
                o.insert("text".into(), json!(s.text));
                for (k, on) in [("bold", s.bold), ("italic", s.italic), ("code", s.code), ("sup", s.sup)] {
                    if on {
                        o.insert(k.into(), json!(true));
                    }
                }
                if let Some(n) = s.note {
                    o.insert("note".into(), json!(n));
                }
                match &s.link {
                    Some(Link::Uri(u)) => {
                        o.insert("link".into(), json!({"uri": u}));
                    }
                    Some(Link::Page(p, top)) => {
                        let mut l = json!({"page": p + 1});
                        if let Some(t) = top {
                            l["top"] = json!(r2(*t));
                        }
                        o.insert("link".into(), l);
                    }
                    None => {}
                }
                Value::Object(o)
            })
            .collect(),
    )
}

/// A page's part of a block: the page, the span of its characters there, its boxes.
type OnPage = (usize, Option<(usize, usize)>, Vec<Value>);

/// One entry a page: the span of its characters there, and its lines' boxes.
fn source(lines: &[Source], region: Option<(usize, Rect)>) -> Value {
    let mut out: Vec<OnPage> = Vec::new();
    let mut add = |page: usize, rect_v: Option<Value>, chars: Option<(usize, usize)>| {
        let i = match out.iter().position(|e| e.0 == page) {
            Some(i) => i,
            None => {
                out.push((page, None, Vec::new()));
                out.len() - 1
            }
        };
        let e = &mut out[i];
        if let Some((a, b)) = chars {
            e.1 = Some(e.1.map_or((a, b), |(x, y)| (x.min(a), y.max(b))));
        }
        if let Some(r) = rect_v
            && !e.2.contains(&r)
        {
            e.2.push(r);
        }
    };
    if let Some((p, r)) = region {
        add(p, Some(rect(&r)), None);
    }
    for s in lines {
        let r = (region.is_none() && s.rect.width() > 0.0).then(|| rect(&s.rect));
        add(s.page, r, (s.chars.end > s.chars.start).then_some((s.chars.start, s.chars.end)));
    }
    Value::Array(
        out.into_iter()
            .map(|(page, chars, rects)| {
                let mut o = json!({"page": page + 1, "rects": rects});
                if let Some((a, b)) = chars {
                    o["chars"] = json!([a, b]);
                }
                o
            })
            .collect(),
    )
}

/// The document's figures as JSON (`reader.figures/1`, what `reader_figures` returns):
/// `{"schema": "reader.figures/1", "figures": [{"page", "rect", "alt", "caption"?}]}`, `page` 1-based
/// and `rect` written as a flow writes a figure's `region` (the same numbers: a tile finds its
/// figure by them), `caption` left out when it has none.
pub fn figures_json(figures: &[FigureRef]) -> Value {
    let list: Vec<Value> = figures
        .iter()
        .map(|f| {
            let mut o = json!({"page": f.page + 1, "rect": rect(&f.rect), "alt": f.alt});
            if let Some(c) = &f.caption {
                o["caption"] = json!(c);
            }
            o
        })
        .collect();
    json!({"schema": "reader.figures/1", "figures": list})
}

impl Flow {
    pub fn to_json(&self) -> Value {
        let blocks: Vec<Value> = self
            .blocks
            .iter()
            .map(|fb| {
                let mut o = match &fb.block {
                    Block::Page { page, empty, reflows } => {
                        let mut o = json!({"kind": "page", "page": page + 1, "empty": empty});
                        if !reflows {
                            o["reflows"] = json!(false);
                        }
                        o
                    }
                    Block::Title(t) => json!({"kind": "title", "spans": spans(t)}),
                    Block::Heading { level, text } => json!({"kind": "heading", "level": level, "spans": spans(text)}),
                    Block::Para(t) => json!({"kind": "para", "spans": spans(t)}),
                    Block::Caption(t) => json!({"kind": "caption", "spans": spans(t)}),
                    Block::List { ordered, items } => json!({"kind": "list", "ordered": ordered, "items": items.iter().map(|(depth, number, t)| {
                        let mut i = json!({"depth": depth, "spans": spans(t)});
                        if let Some(n) = number {
                            i["number"] = json!(n);
                        }
                        i
                    }).collect::<Vec<_>>()}),
                    Block::Code(lines) => json!({"kind": "code", "lines": lines}),
                    Block::Footnote { n, mark, text, .. } => json!({"kind": "footnote", "n": n, "mark": mark, "spans": spans(text)}),
                    Block::Figure { alt, .. } => json!({"kind": "figure", "alt": alt}),
                    Block::Table { rows, header_rows, method, spans, widths } => {
                        let mut t = json!({"kind": "table", "rows": rows, "header_rows": header_rows, "method": match method {
                            crate::TableMethod::Lattice => "lattice",
                            crate::TableMethod::Hybrid => "hybrid",
                            crate::TableMethod::Stream => "stream",
                        }});
                        // Cells over several rows or columns, [row, col, rows, cols] ("spans" is
                        // the text blocks' inline spans), and the columns' shares of the width.
                        if !spans.is_empty() {
                            t["merged"] = json!(spans.iter().map(|s| [s.row, s.col, s.rows, s.cols]).collect::<Vec<_>>());
                        }
                        if !widths.is_empty() {
                            t["widths"] = json!(widths.iter().map(|&w| (f64::from(w) * 1000.0).round() / 1000.0).collect::<Vec<_>>());
                        }
                        // The grid a reading view sets (`table_cells`): the source columns kept, and
                        // each cell where it starts, over `rows` rows and `cols` kept columns.
                        let grid = crate::table_cells(rows, spans);
                        t["kept"] = json!(grid.kept);
                        t["cells"] = json!(grid.cells.iter().map(|c| json!({"row": c.row, "rows": c.rows, "at": c.at, "cols": c.cols, "text": c.text})).collect::<Vec<_>>());
                        t
                    }
                };
                if let Some((p, r)) = fb.region {
                    o["region"] = json!({"page": p + 1, "rect": rect(&r)});
                }
                if !matches!(fb.block, Block::Page { .. }) {
                    o["source"] = source(&fb.source, fb.region);
                }
                o
            })
            .collect();
        let mut root = json!({
            "schema": "reader.flow/1",
            "first_page": self.pages.first().map_or(0, |p| p + 1),
            "page_count": self.pages.len(),
            "blocks": blocks,
        });
        if let Some(size) = self.body_size {
            root["body_size"] = json!(r2(size));
        }
        if !self.runs.is_empty() {
            root["runs"] = json!(self.runs.iter().map(|r| json!({"figures": r.figures.iter().map(|(f, c)| json!([f, c])).collect::<Vec<_>>(), "shared": r.shared, "rtl": r.rtl})).collect::<Vec<_>>());
        }
        root
    }
}
