//! The catalog's navigation and presentation entries: named destinations (ISO 32000-1 12.3.2.3),
//! page labels (12.4.2), the open action (12.6.2) and viewer settings (12.2).
//!
//! Every accepted point is page space (top-left origin, y down); destinations convert it to PDF
//! user space through the page's geometry, as the page is shown (rotation and crop included).

use super::{PageGeom, catalog_of, names_child, put_names_child, put_sub, real, sub_dict};
use crate::pdf::{Dict, EditDoc, Obj};
use crate::util::{decode_text, encode_text, invalid};
use reader_core::Result;

/// How a viewer fits the page a destination names. Points are page space, from the displayed
/// top-left.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum DestFit {
    /// A point and a zoom; `None` leaves that part as the viewer has it.
    Xyz { left: Option<f64>, top: Option<f64>, zoom: Option<f64> },
    /// The whole page.
    Fit,
    /// The page's width, from `top` down.
    FitH { top: Option<f64> },
    /// The page's height, from `left` across.
    FitV { left: Option<f64> },
    /// A rectangle of the page.
    FitR { rect: [f64; 4] },
    /// The page's visible content.
    FitB,
}

fn page_ref(d: &EditDoc, page: usize) -> Result<crate::pdf::Ref> {
    let r = d.page(page)?;
    Ok(r)
}

impl DestFit {
    /// The fit's operands after `/Page /Name`, in PDF user space.
    fn operands(&self, d: &EditDoc, page: usize) -> Result<Vec<Obj>> {
        let id = page_ref(d, page)?;
        let geom = PageGeom::of(d, id);
        let inv = geom.to_page().inverse();
        let user = |x: f64, y: f64| {
            let p = inv * kurbo::Point::new(x, y);
            (p.x, p.y)
        };
        let mut out = Vec::new();
        match self {
            DestFit::Xyz { left, top, zoom } => {
                out.push(Obj::name(b"XYZ"));
                match (left, top) {
                    (Some(x), Some(y)) => {
                        let (ux, uy) = user(*x, *y);
                        out.push(real(ux));
                        out.push(real(uy));
                    }
                    (Some(x), None) => {
                        let (ux, _) = user(*x, 0.0);
                        out.push(real(ux));
                        out.push(Obj::Null);
                    }
                    (None, Some(y)) => {
                        let (_, uy) = user(0.0, *y);
                        out.push(Obj::Null);
                        out.push(real(uy));
                    }
                    (None, None) => {
                        out.push(Obj::Null);
                        out.push(Obj::Null);
                    }
                }
                out.push(zoom.filter(|z| *z > 0.0).map(real).unwrap_or(Obj::Null));
            }
            DestFit::Fit => out.push(Obj::name(b"Fit")),
            DestFit::FitH { top } => {
                out.push(Obj::name(b"FitH"));
                match top {
                    Some(y) => out.push(real(user(0.0, *y).1)),
                    None => out.push(Obj::Null),
                }
            }
            DestFit::FitV { left } => {
                out.push(Obj::name(b"FitV"));
                match left {
                    Some(x) => out.push(real(user(*x, 0.0).0)),
                    None => out.push(Obj::Null),
                }
            }
            DestFit::FitR { rect } => {
                out.push(Obj::name(b"FitR"));
                let r = geom.user_rect(*rect);
                out.extend(r.iter().map(|v| real(*v)));
            }
            DestFit::FitB => out.push(Obj::name(b"FitB")),
        }
        Ok(out)
    }

    /// The whole destination array: the page then the fit.
    pub fn array(&self, d: &EditDoc, page: usize) -> Result<Vec<Obj>> {
        let mut out = vec![Obj::Ref(page_ref(d, page)?)];
        out.extend(self.operands(d, page)?);
        Ok(out)
    }

    /// The fit's PDF name, as reports spell it.
    pub fn name(&self) -> &'static str {
        match self {
            DestFit::Xyz { .. } => "XYZ",
            DestFit::Fit => "Fit",
            DestFit::FitH { .. } => "FitH",
            DestFit::FitV { .. } => "FitV",
            DestFit::FitR { .. } => "FitR",
            DestFit::FitB => "FitB",
        }
    }
}

/// A named destination: a name, an 0-based page, and how to show it.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct NamedDest {
    pub name: String,
    pub page: usize,
    pub fit: DestFit,
}

/// How a page label numbers its pages.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum LabelStyle {
    /// `1, 2, 3`.
    Decimal,
    /// `I, II, III`.
    UpperRoman,
    /// `i, ii, iii`.
    LowerRoman,
    /// `A, B, C`.
    UpperAlpha,
    /// `a, b, c`.
    LowerAlpha,
    /// No number; only the prefix.
    None,
}

impl LabelStyle {
    /// The `/S` name, or `None` for a prefix-only label.
    pub fn name(self) -> Option<&'static [u8]> {
        Some(match self {
            LabelStyle::Decimal => b"D",
            LabelStyle::UpperRoman => b"R",
            LabelStyle::LowerRoman => b"r",
            LabelStyle::UpperAlpha => b"A",
            LabelStyle::LowerAlpha => b"a",
            LabelStyle::None => return None,
        })
    }

    /// `D`, `R`, `r`, `A`, `a` or `none`, as the command line takes them.
    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "D" => LabelStyle::Decimal,
            "R" => LabelStyle::UpperRoman,
            "r" => LabelStyle::LowerRoman,
            "A" => LabelStyle::UpperAlpha,
            "a" => LabelStyle::LowerAlpha,
            "none" => LabelStyle::None,
            _ => return None,
        })
    }
}

/// A page label range: from `start_page` (0-based) on, in `style`, after `prefix`, the number
/// starting at `start_num` (1 or more).
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct PageLabelRange {
    pub start_page: usize,
    pub style: LabelStyle,
    pub prefix: Option<String>,
    pub start_num: u32,
}

/// What opening the document does.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub enum OpenAction {
    /// Show a page, fitted this way.
    GoTo { page: usize, fit: DestFit },
    /// Go to the document's named destination.
    GoToNamed(String),
    /// Open a URI.
    Uri(String),
    /// Nothing (the entry is removed).
    Clear,
}

/// How the document opens and how a viewer presents it. `None` leaves an entry untouched.
#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct ViewerSettings {
    /// `UseNone`, `UseOutlines`, `UseThumbs`, `FullScreen`, `UseOC`, `UseAttachments`.
    pub page_mode: Option<String>,
    /// `SinglePage`, `OneColumn`, `TwoColumnLeft`, `TwoColumnRight`, `TwoPageLeft`, `TwoPageRight`.
    pub page_layout: Option<String>,
    /// `L2R` or `R2L`.
    pub direction: Option<String>,
    /// `/ViewerPreferences /NonFullScreenPageMode`: `UseNone`, `UseOutlines`, `UseThumbs` or
    /// `UseOC` — the mode full screen exits into.
    #[serde(default)]
    pub non_full_screen_page_mode: Option<String>,
    /// `/ViewerPreferences /DisplayDocTitle`.
    pub display_doc_title: Option<bool>,
    pub hide_toolbar: Option<bool>,
    pub hide_menubar: Option<bool>,
    pub hide_window_ui: Option<bool>,
    pub fit_window: Option<bool>,
    pub center_window: Option<bool>,
}

const PAGE_MODES: [&str; 6] = ["UseNone", "UseOutlines", "UseThumbs", "FullScreen", "UseOC", "UseAttachments"];
const NON_FULL_SCREEN_PAGE_MODES: [&str; 4] = ["UseNone", "UseOutlines", "UseThumbs", "UseOC"];
const PAGE_LAYOUTS: [&str; 6] = ["SinglePage", "OneColumn", "TwoColumnLeft", "TwoColumnRight", "TwoPageLeft", "TwoPageRight"];

impl ViewerSettings {
    /// Whether it asks for nothing.
    pub fn is_empty(&self) -> bool {
        self.page_mode.is_none()
            && self.page_layout.is_none()
            && self.direction.is_none()
            && self.non_full_screen_page_mode.is_none()
            && self.display_doc_title.is_none()
            && self.hide_toolbar.is_none()
            && self.hide_menubar.is_none()
            && self.hide_window_ui.is_none()
            && self.fit_window.is_none()
            && self.center_window.is_none()
    }
}

/// The document's destinations: those in the name tree plus the legacy `/Catalog /Dests`
/// dictionary, which a merge must carry rather than replace.
fn existing_dests(d: &EditDoc, cat: &Dict) -> Vec<(Vec<u8>, Obj)> {
    // One entry per name: the name tree wins over a legacy /Dests entry of the same name.
    let mut map: std::collections::BTreeMap<Vec<u8>, Obj> = names_child(d, cat, b"Dests").into_iter().collect();
    if let Some(legacy) = d.dget(cat, b"Dests").and_then(|o| o.as_dict().cloned()) {
        for (k, v) in legacy.iter() {
            map.entry(k.clone()).or_insert_with(|| v.clone());
        }
    }
    map.into_iter().collect()
}

/// Validate and write one destination.
fn dest_value(d: &EditDoc, dest: &NamedDest) -> Result<Obj> {
    if dest.name.trim().is_empty() {
        return Err(invalid("a destination needs a name"));
    }
    if dest.page >= d.page_count() {
        return Err(invalid(format!("page {} is not in the document ({} pages)", dest.page + 1, d.page_count())));
    }
    Ok(Obj::Array(dest.fit.array(d, dest.page)?))
}

/// Add (or, with `replace`, set) named destinations, keeping unrelated names (embedded files,
/// JavaScript) and the entries not named.
pub fn set_dests(d: &mut EditDoc, dests: &[NamedDest], replace: bool) -> Result<()> {
    let (root, mut cat) = catalog_of(d)?;
    let mut entries = if replace { Vec::new() } else { existing_dests(d, &cat) };
    for dest in dests {
        let value = dest_value(d, dest)?;
        let key = encode_text(&dest.name);
        entries.retain(|(k, _)| *k != key);
        entries.push((key, value));
    }
    put_names_child(d, &mut cat, b"Dests", entries);
    // The legacy dictionary is folded into the name tree.
    cat.remove(b"Dests");
    d.set(root, Obj::Dict(cat));
    Ok(())
}

/// Remove named destinations by name; returns how many went.
pub fn delete_dests(d: &mut EditDoc, names: &[String]) -> Result<usize> {
    let (root, mut cat) = catalog_of(d)?;
    let entries = existing_dests(d, &cat);
    let mut removed = 0;
    let mut keep = Vec::with_capacity(entries.len());
    for (key, value) in entries {
        let text = decode_text(&key);
        let hit = names.iter().any(|n| *n == text || n.as_bytes() == key.as_slice());
        if hit {
            removed += 1;
        } else {
            keep.push((key, value));
        }
    }
    if removed > 0 {
        put_names_child(d, &mut cat, b"Dests", keep);
        cat.remove(b"Dests");
        d.set(root, Obj::Dict(cat));
    }
    Ok(removed)
}

/// Set the page labels. Empty removes them; ranges are sorted, and a later one at the same page
/// replaces an earlier one.
pub fn set_page_labels(d: &mut EditDoc, ranges: &[PageLabelRange]) -> Result<()> {
    let (root, mut cat) = catalog_of(d)?;
    if ranges.is_empty() {
        cat.remove(b"PageLabels");
        d.set(root, Obj::Dict(cat));
        return Ok(());
    }
    let n = d.page_count();
    let mut list: Vec<&PageLabelRange> = ranges.iter().collect();
    list.sort_by_key(|r| r.start_page);
    let mut entries = Vec::with_capacity(list.len());
    for r in list {
        if r.start_page >= n {
            return Err(invalid(format!("page {} is not in the document ({n} pages)", r.start_page + 1)));
        }
        if r.start_num < 1 {
            return Err(invalid("page label numbers start at 1 or more"));
        }
        let mut sd = Dict::new();
        if let Some(s) = r.style.name() {
            sd.set("S", Obj::name(s));
        }
        if let Some(p) = r.prefix.as_deref().filter(|p| !p.is_empty()) {
            sd.set("P", Obj::Str(encode_text(p)));
        }
        if r.start_num != 1 {
            sd.set("St", Obj::Int(r.start_num as i64));
        }
        entries.push((r.start_page as i64, Obj::Dict(sd)));
    }
    // ISO 32000-1 12.4.2: the tree must start at page 0, or a viewer rejects it whole.
    if let Some((first, _)) = entries.first()
        && *first > 0
    {
        let mut sd = Dict::new();
        sd.set("S", Obj::name(b"D"));
        entries.insert(0, (0, Obj::Dict(sd)));
    }
    let tree = crate::pdf::trees::write_number_tree(d, entries);
    cat.set("PageLabels", Obj::Ref(tree));
    d.set(root, Obj::Dict(cat));
    Ok(())
}

/// The action a destination becomes when it is an action: `/D` holds the destination array.
fn goto_action(d: &EditDoc, page: usize, fit: &DestFit) -> Result<Dict> {
    let mut a = Dict::new();
    a.set("S", Obj::name(b"GoTo"));
    a.set("D", Obj::Array(fit.array(d, page)?));
    Ok(a)
}

/// Set what opening the document does (or remove it).
pub fn set_open_action(d: &mut EditDoc, action: &OpenAction) -> Result<()> {
    let (root, mut cat) = catalog_of(d)?;
    match action {
        OpenAction::Clear => {
            cat.remove(b"OpenAction");
        }
        OpenAction::GoTo { page, fit } => {
            if *page >= d.page_count() {
                return Err(invalid(format!("page {} is not in the document ({} pages)", page + 1, d.page_count())));
            }
            cat.set("OpenAction", Obj::Dict(goto_action(d, *page, fit)?));
        }
        OpenAction::GoToNamed(name) => {
            if name.trim().is_empty() {
                return Err(invalid("a named open action needs a name"));
            }
            let mut a = Dict::new();
            a.set("S", Obj::name(b"GoTo"));
            a.set("D", Obj::Str(encode_text(name)));
            cat.set("OpenAction", Obj::Dict(a));
        }
        OpenAction::Uri(uri) => {
            if uri.trim().is_empty() {
                return Err(invalid("an open action URI needs a URI"));
            }
            let mut a = Dict::new();
            a.set("S", Obj::name(b"URI"));
            a.set("URI", Obj::Str(encode_text(uri.trim())));
            cat.set("OpenAction", Obj::Dict(a));
        }
    }
    d.set(root, Obj::Dict(cat));
    Ok(())
}

/// Set the viewer's presentation settings, preserving every `/ViewerPreferences` entry not named.
pub fn set_viewer_settings(d: &mut EditDoc, settings: &ViewerSettings) -> Result<()> {
    if let Some(mode) = &settings.page_mode
        && !PAGE_MODES.contains(&mode.as_str())
    {
        return Err(invalid(format!("`{mode}` isn't a page mode: {}", PAGE_MODES.join(", "))));
    }
    if let Some(layout) = &settings.page_layout
        && !PAGE_LAYOUTS.contains(&layout.as_str())
    {
        return Err(invalid(format!("`{layout}` isn't a page layout: {}", PAGE_LAYOUTS.join(", "))));
    }
    if let Some(dir) = &settings.direction
        && !matches!(dir.as_str(), "L2R" | "R2L")
    {
        return Err(invalid(format!("`{dir}` isn't a direction: L2R or R2L")));
    }
    if let Some(mode) = &settings.non_full_screen_page_mode
        && !NON_FULL_SCREEN_PAGE_MODES.contains(&mode.as_str())
    {
        return Err(invalid(format!("`{mode}` isn't a non-full-screen page mode: {}", NON_FULL_SCREEN_PAGE_MODES.join(", "))));
    }
    let (root, mut cat) = catalog_of(d)?;
    if let Some(mode) = &settings.page_mode {
        cat.set("PageMode", Obj::name(mode.as_bytes()));
    }
    if let Some(layout) = &settings.page_layout {
        cat.set("PageLayout", Obj::name(layout.as_bytes()));
    }
    let prefs_needed = settings.direction.is_some()
        || settings.non_full_screen_page_mode.is_some()
        || settings.display_doc_title.is_some()
        || settings.hide_toolbar.is_some()
        || settings.hide_menubar.is_some()
        || settings.hide_window_ui.is_some()
        || settings.fit_window.is_some()
        || settings.center_window.is_some();
    if prefs_needed {
        let (prefs_ref, mut prefs) = sub_dict(d, &cat, b"ViewerPreferences");
        if let Some(dir) = &settings.direction {
            prefs.set("Direction", Obj::name(dir.as_bytes()));
        }
        if let Some(mode) = &settings.non_full_screen_page_mode {
            prefs.set("NonFullScreenPageMode", Obj::name(mode.as_bytes()));
        }
        for (key, value) in [
            (b"DisplayDocTitle".as_slice(), settings.display_doc_title),
            (b"HideToolbar".as_slice(), settings.hide_toolbar),
            (b"HideMenubar".as_slice(), settings.hide_menubar),
            (b"HideWindowUI".as_slice(), settings.hide_window_ui),
            (b"FitWindow".as_slice(), settings.fit_window),
            (b"CenterWindow".as_slice(), settings.center_window),
        ] {
            if let Some(v) = value {
                prefs.set(key, Obj::Bool(v));
            }
        }
        put_sub(d, &mut cat, b"ViewerPreferences", prefs_ref, prefs);
    }
    d.set(root, Obj::Dict(cat));
    Ok(())
}

/// Read back how a viewer is asked to present the document (`/PageMode`, `/PageLayout` and
/// `/ViewerPreferences`). Entries that are absent are `None`.
pub fn get_viewer_settings(d: &EditDoc) -> Result<ViewerSettings> {
    let (_, cat) = catalog_of(d)?;
    let prefs = d.dget(&cat, b"ViewerPreferences").and_then(|o| o.as_dict().cloned()).unwrap_or_default();
    let flag = |k: &[u8]| {
        d.dget(&prefs, k).and_then(|o| match o {
            Obj::Bool(b) => Some(b),
            _ => None,
        })
    };
    let name = |k: &[u8]| prefs.name(k).map(|n| String::from_utf8_lossy(n).into_owned());
    Ok(ViewerSettings {
        page_mode: cat.name(b"PageMode").map(|n| String::from_utf8_lossy(n).into_owned()),
        page_layout: cat.name(b"PageLayout").map(|n| String::from_utf8_lossy(n).into_owned()),
        direction: name(b"Direction"),
        non_full_screen_page_mode: name(b"NonFullScreenPageMode"),
        display_doc_title: flag(b"DisplayDocTitle"),
        hide_toolbar: flag(b"HideToolbar"),
        hide_menubar: flag(b"HideMenubar"),
        hide_window_ui: flag(b"HideWindowUI"),
        fit_window: flag(b"FitWindow"),
        center_window: flag(b"CenterWindow"),
    })
}
