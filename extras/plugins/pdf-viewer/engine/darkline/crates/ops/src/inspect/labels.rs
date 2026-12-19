//! Named destinations and page labels.

use super::{Inspector, name, text};
use hayro_interpret::hayro_syntax::object::{Array, Dict, Object, ObjectIdentifier};
use serde::Serialize;
use std::collections::{BTreeMap, HashSet};

#[derive(Clone, Debug, Serialize, schemars::JsonSchema)]
pub struct NamedDestInfo {
    pub name: String,
    /// 1-based target page (absent when it points nowhere in the document).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub page: Option<usize>,
    /// `XYZ`, `Fit`, `FitH`, `FitV`, `FitR`, `FitB`, `FitBH` or `FitBV`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fit: Option<String>,
    /// Where the destination puts the top of the view, page space.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub top: Option<f64>,
}

#[derive(Clone, Debug, Serialize, schemars::JsonSchema)]
pub struct PageLabelRangeInfo {
    /// 1-based page the range starts at.
    pub start_page: usize,
    /// `D`, `R`, `r`, `A`, `a`, or `none` for a prefix alone.
    pub style: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub prefix: Option<String>,
    pub start_num: u32,
}

#[derive(Clone, Debug, Serialize, schemars::JsonSchema)]
pub struct PageLabelInfo {
    pub page: usize,
    /// The label as a viewer shows it (`i`, `ii`, `Ch-1`...).
    pub label: String,
}

fn roman(mut n: i64) -> String {
    if n <= 0 {
        return n.to_string();
    }
    const V: [(i64, &str); 13] = [
        (1000, "M"),
        (900, "CM"),
        (500, "D"),
        (400, "CD"),
        (100, "C"),
        (90, "XC"),
        (50, "L"),
        (40, "XL"),
        (10, "X"),
        (9, "IX"),
        (5, "V"),
        (4, "IV"),
        (1, "I"),
    ];
    let mut s = String::new();
    for (value, glyph) in V {
        while n >= value {
            s.push_str(glyph);
            n -= value;
        }
    }
    s
}

fn alpha(mut n: i64) -> String {
    if n <= 0 {
        return n.to_string();
    }
    let mut s = String::new();
    while n > 0 {
        let r = (n - 1) % 26;
        s.insert(0, (b'A' + r as u8) as char);
        n = (n - 1) / 26;
    }
    s
}

fn number(style: &str, n: i64) -> String {
    match style {
        "R" => roman(n),
        "r" => roman(n).to_lowercase(),
        "A" => alpha(n),
        "a" => alpha(n).to_lowercase(),
        "D" => n.to_string(),
        _ => String::new(),
    }
}

impl Inspector {
    /// Number tree entries, in tree order.
    fn number_tree<'a>(&'a self, node: &Dict<'a>, depth: usize, seen: &mut HashSet<ObjectIdentifier>, f: &mut dyn FnMut(i64, Object<'a>)) {
        if depth > 64 {
            return;
        }
        if let Some(id) = node.obj_id()
            && !seen.insert(id)
        {
            return;
        }
        if let Some(nums) = node.get::<Array<'_>>(b"Nums") {
            let mut it = nums.raw_iter();
            while let (Some(k), Some(v)) = (it.next(), it.next()) {
                if let Some(k) = self.get(k).and_then(|o| match o {
                    Object::Number(n) => Some(n.as_f64()),
                    _ => None,
                }) && let Some(v) = self.get(v)
                {
                    f(k as i64, v);
                }
            }
        }
        if let Some(kids) = node.get::<Array<'_>>(b"Kids") {
            for kid in kids.iter::<Dict<'_>>() {
                self.number_tree(&kid, depth + 1, seen, f);
            }
        }
    }

    /// The document's named destinations, sorted by name.
    pub fn destinations(&self) -> Vec<NamedDestInfo> {
        let mut out: Vec<NamedDestInfo> = self
            .named_dests()
            .iter()
            .map(|(key, dest)| NamedDestInfo {
                name: crate::util::decode_text(key),
                page: dest.page,
                fit: Some(dest.fit.clone()),
                top: dest.y.map(|y| (y as f64 * 100.0).round() / 100.0),
            })
            .collect();
        out.sort_by(|a, b| a.name.cmp(&b.name));
        out
    }

    /// The page label ranges, and every page's rendered label.
    pub fn page_labels(&self) -> (Vec<PageLabelRangeInfo>, Vec<PageLabelInfo>) {
        let Some(tree) = self.catalog().and_then(|c| c.get::<Dict<'_>>(b"PageLabels")) else { return (Vec::new(), Vec::new()) };
        let mut raw: Vec<(i64, Dict<'_>)> = Vec::new();
        self.number_tree(&tree, 0, &mut HashSet::new(), &mut |k, v| {
            if let Object::Dict(d) = v {
                raw.push((k, d));
            }
        });
        raw.sort_by_key(|(k, _)| *k);
        let mut map = BTreeMap::new();
        for (start, d) in raw {
            let style = name(&d, b"S").unwrap_or_else(|| "none".into());
            let prefix = text(&d, b"P");
            let start_num = d.get::<i64>(b"St").unwrap_or(1).max(1) as u32;
            map.insert(start, PageLabelRangeInfo { start_page: start.max(0) as usize + 1, style, prefix, start_num });
        }
        let ranges: Vec<PageLabelRangeInfo> = map.values().cloned().collect();
        let mut pages = Vec::with_capacity(self.page_count());
        for p in 0..self.page_count() {
            let label = ranges.iter().rev().find(|r| r.start_page <= p + 1).map_or_else(String::new, |r| {
                let n = r.start_num as i64 + (p + 1 - r.start_page) as i64;
                let mut s = r.prefix.clone().unwrap_or_default();
                s.push_str(&number(&r.style, n));
                s
            });
            pages.push(PageLabelInfo { page: p + 1, label });
        }
        (ranges, pages)
    }
}