use std::collections::BTreeMap;
use std::sync::RwLock;
use std::sync::atomic::{AtomicU32, Ordering};

use serde_json::{Map, Value};

use crate::tokens::TypeSize;

pub const LOOK_KEYS: [&str; 4] = ["type", "metrics", "layout", "icons"];
pub const MONO_FAMILY: &str = if cfg!(target_os = "macos") {
    "Menlo"
} else if cfg!(windows) {
    "Consolas"
} else {
    "monospace"
};
pub const TYPE_SIZES: [(&str, TypeSize); 7] = [
    ("badge", TypeSize::Badge),
    ("tiny", TypeSize::Tiny),
    ("caption", TypeSize::Caption),
    ("small", TypeSize::Small),
    ("body", TypeSize::Body),
    ("title", TypeSize::Title),
    ("large", TypeSize::Large),
];
const WEIGHTS: [(&str, &str); 4] = [
    ("regular", "400"),
    ("medium", "500"),
    ("semibold", "600"),
    ("bold", "700"),
];
const FONT_WEIGHTS: [&str; 9] = [
    "100", "200", "300", "400", "500", "600", "700", "800", "900",
];
const RADII: [(&str, f32, f32); 7] = [
    ("row", crate::layout::sidebar::ROW_RADIUS, 24.0),
    ("pinned", crate::layout::sidebar::PINNED_TILE_RADIUS, 24.0),
    ("tile", crate::tokens::radius::CONTROL, 24.0),
    ("control", crate::tokens::radius::BADGE, 12.0),
    ("toolbar", crate::tokens::radius::TOOLBAR, 24.0),
    ("panel", crate::tokens::radius::CARD, 28.0),
    ("sheet", crate::tokens::radius::SHEET, 32.0),
];
pub const CHROME_PARTS: [&str; 7] = [
    "pinned",
    "newTab",
    "addressField",
    "navButtons",
    "sidebarButton",
    "downloads",
    "profile",
];
const PLACES: [&str; 2] = ["top", "bottom"];
pub const ROW_HEIGHT: f32 = 34.0;
pub const ROW_GAP: f32 = 3.0;
pub const PINNED_HEIGHT: f32 = 41.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LookMetrics {
    pub row_height: f32,
    pub row_gap: f32,
    pub pinned_height: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ThemeLook {
    pub family: Option<String>,
    pub mono: String,
    pub sizes: [f32; 7],
    pub weights: [String; 4],
    pub metrics: LookMetrics,
    pub sidebar_width: Option<f32>,
    pub radii: BTreeMap<String, f32>,
    pub hidden: Vec<String>,
    pub address_field_bottom: bool,
    pub new_tab: Option<String>,
    pub icons: BTreeMap<String, String>,
}

impl Default for ThemeLook {
    fn default() -> Self {
        ThemeLook {
            family: None,
            mono: MONO_FAMILY.to_owned(),
            sizes: TYPE_SIZES.map(|(_, size)| size.base_points()),
            weights: WEIGHTS.map(|(_, w)| w.to_owned()),
            metrics: LookMetrics {
                row_height: ROW_HEIGHT,
                row_gap: ROW_GAP,
                pinned_height: PINNED_HEIGHT,
            },
            sidebar_width: None,
            radii: RADII
                .iter()
                .map(|(k, v, _)| ((*k).to_owned(), *v))
                .collect(),
            hidden: Vec::new(),
            address_field_bottom: false,
            new_tab: None,
            icons: BTreeMap::new(),
        }
    }
}

fn is_family(text: &str) -> bool {
    let n = text.chars().count();
    (1..=64).contains(&n)
        && !text.starts_with(char::is_whitespace)
        && !text.ends_with(char::is_whitespace)
}

fn is_symbol(text: &str) -> bool {
    !text.is_empty()
        && text.split('.').all(|part| {
            !part.is_empty()
                && part
                    .chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
        })
}

fn number(value: &Value, min: f32, max: f32) -> Option<f32> {
    value
        .as_f64()
        .map(|v| v as f32)
        .filter(|v| v.is_finite() && *v >= min && *v <= max)
}

fn size_range(size: f32) -> (f32, f32) {
    ((size * 0.75).round(), (size * 1.6).round())
}

fn number_rule(min: f32, max: f32) -> String {
    format!("must be a number from {min} to {max}")
}

fn unknown(path: &str, key: &str, noun: &str, keys: &[&str]) -> String {
    format!("{path}.{key} isn't a {noun} key ({})", keys.join(", "))
}

fn quoted(value: &Value) -> String {
    serde_json::to_string(value).unwrap_or_default()
}

fn parse_type(
    path: &str,
    block: &Map<String, Value>,
    look: &mut ThemeLook,
    report: &mut dyn FnMut(String),
) {
    let keys = ["family", "mono", "scale", "sizes", "weights"];
    let mut scale = 1.0;
    let mut sizes = look.sizes;
    for (key, value) in block {
        let at = format!("{path}.{key}");
        match key.as_str() {
            "family" | "mono" => match value.as_str().filter(|t| is_family(t)) {
                Some(family) if key == "family" => look.family = Some(family.to_owned()),
                Some(family) => look.mono = family.to_owned(),
                None => report(format!(
                    "{at} must be a font family name (1 to 64 characters, no space at either end)"
                )),
            },
            "scale" => match number(value, 0.85, 1.3) {
                Some(v) => scale = v,
                None => report(format!("{at} {}", number_rule(0.85, 1.3))),
            },
            "sizes" => {
                let Some(given) = value.as_object() else {
                    report(format!("{at} must be an object"));
                    continue;
                };
                let names: Vec<&str> = TYPE_SIZES.iter().map(|(n, _)| *n).collect();
                for (name, v) in given {
                    match TYPE_SIZES.iter().position(|(n, _)| n == name) {
                        None => report(unknown(&at, name, "text size", &names)),
                        Some(index) => {
                            let (min, max) = size_range(TYPE_SIZES[index].1.base_points());
                            match number(v, min, max) {
                                Some(v) => sizes[index] = v,
                                None => report(format!("{at}.{name} {}", number_rule(min, max))),
                            }
                        }
                    }
                }
            }
            "weights" => {
                let Some(given) = value.as_object() else {
                    report(format!("{at} must be an object"));
                    continue;
                };
                let names: Vec<&str> = WEIGHTS.iter().map(|(n, _)| *n).collect();
                for (name, v) in given {
                    match WEIGHTS.iter().position(|(n, _)| n == name) {
                        None => report(unknown(&at, name, "weight", &names)),
                        Some(index) => {
                            let weight = match v {
                                Value::Number(n) => n.to_string(),
                                Value::String(s) => s.clone(),
                                _ => String::new(),
                            };
                            if FONT_WEIGHTS.contains(&weight.as_str()) {
                                look.weights[index] = weight;
                            } else {
                                report(format!(
                                    "{at}.{name} must be a weight from \"100\" to \"900\" in steps of 100"
                                ));
                            }
                        }
                    }
                }
            }
            _ => report(unknown(path, key, "type", &keys)),
        }
    }
    look.sizes = sizes.map(|size| (size * scale * 100.0).round() / 100.0);
}

fn parse_metrics(
    path: &str,
    block: &Map<String, Value>,
    look: &mut ThemeLook,
    report: &mut dyn FnMut(String),
) {
    let keys = [
        "rowHeight",
        "rowGap",
        "pinnedHeight",
        "sidebarWidth",
        "radius",
    ];
    for (key, value) in block {
        let at = format!("{path}.{key}");
        let set = |min: f32, max: f32, report: &mut dyn FnMut(String)| -> Option<f32> {
            let got = number(value, min, max);
            if got.is_none() {
                report(format!("{at} {}", number_rule(min, max)));
            }
            got
        };
        match key.as_str() {
            "rowHeight" => {
                if let Some(v) = set(24.0, 56.0, report) {
                    look.metrics.row_height = v;
                }
            }
            "rowGap" => {
                if let Some(v) = set(0.0, 12.0, report) {
                    look.metrics.row_gap = v;
                }
            }
            "pinnedHeight" => {
                if let Some(v) = set(28.0, 72.0, report) {
                    look.metrics.pinned_height = v;
                }
            }
            "sidebarWidth" => {
                if let Some(v) = set(160.0, 400.0, report) {
                    look.sidebar_width = Some(v);
                }
            }
            "radius" => {
                let Some(given) = value.as_object() else {
                    report(format!("{at} must be an object"));
                    continue;
                };
                let names: Vec<&str> = RADII.iter().map(|(n, _, _)| *n).collect();
                for (name, v) in given {
                    match RADII.iter().find(|(n, _, _)| n == name) {
                        None => report(unknown(&at, name, "radius", &names)),
                        Some((_, _, max)) => match number(v, 0.0, *max) {
                            Some(v) => {
                                look.radii.insert(name.clone(), v);
                            }
                            None => report(format!("{at}.{name} {}", number_rule(0.0, *max))),
                        },
                    }
                }
            }
            _ => report(unknown(path, key, "metrics", &keys)),
        }
    }
}

fn parse_layout(
    path: &str,
    block: &Map<String, Value>,
    look: &mut ThemeLook,
    report: &mut dyn FnMut(String),
) {
    let keys = ["hide", "addressField", "newTab"];
    let places = PLACES.join(", ");
    for (key, value) in block {
        let at = format!("{path}.{key}");
        match key.as_str() {
            "hide" => {
                let Some(parts) = value.as_array() else {
                    report(format!(
                        "{at} must be a list of parts ({})",
                        CHROME_PARTS.join(", ")
                    ));
                    continue;
                };
                look.hidden.clear();
                for part in parts {
                    match part.as_str().filter(|p| CHROME_PARTS.contains(p)) {
                        Some(part) => look.hidden.push(part.to_owned()),
                        None => report(format!(
                            "{at} has {}, which isn't a part ({})",
                            quoted(part),
                            CHROME_PARTS.join(", ")
                        )),
                    }
                }
            }
            "addressField" | "newTab" => match value.as_str().filter(|p| PLACES.contains(p)) {
                Some(place) if key == "addressField" => {
                    look.address_field_bottom = place == "bottom"
                }
                Some(place) => look.new_tab = Some(place.to_owned()),
                None => report(format!("{at} must be one of {places}")),
            },
            _ => report(unknown(path, key, "layout", &keys)),
        }
    }
}

fn parse_icons(path: &str, value: &Value, look: &mut ThemeLook, report: &mut dyn FnMut(String)) {
    let Some(given) = value.as_object() else {
        report(format!("{path} must be an object of SF Symbol names"));
        return;
    };
    for (name, replacement) in given {
        if !is_symbol(name) {
            report(format!(
                "{path} has {}, which isn't an SF Symbol name (lowercase letters, digits and dots)",
                quoted(&Value::String(name.clone()))
            ));
        } else if let Some(replacement) = replacement.as_str().filter(|r| is_symbol(r)) {
            look.icons.insert(name.clone(), replacement.to_owned());
        } else {
            report(format!(
                "{path}.{name} must be an SF Symbol name (lowercase letters, digits and dots)"
            ));
        }
    }
}

pub fn parse_look(
    file: &str,
    doc: &Map<String, Value>,
    problems: &mut Vec<String>,
) -> Option<ThemeLook> {
    let mut look = ThemeLook::default();
    apply_look(&mut look, doc, |problem| {
        problems.push(format!("{file}: {problem}"))
    });
    (look != ThemeLook::default()).then_some(look)
}

pub(crate) fn apply_look(
    look: &mut ThemeLook,
    doc: &Map<String, Value>,
    mut report: impl FnMut(String),
) {
    for key in LOOK_KEYS {
        let Some(value) = doc.get(key) else {
            continue;
        };
        if key == "icons" {
            parse_icons(key, value, look, &mut report);
            continue;
        }
        let Some(block) = value.as_object() else {
            report(format!("{key} must be an object"));
            continue;
        };
        match key {
            "type" => parse_type(key, block, look, &mut report),
            "metrics" => parse_metrics(key, block, look, &mut report),
            _ => parse_layout(key, block, look, &mut report),
        }
    }
}

#[derive(Default)]
struct Looks {
    base: Option<ThemeLook>,
    plugin: crate::plugin_style::Style,
    effective: Option<ThemeLook>,
}

impl Looks {
    fn publish(&mut self) {
        self.effective = self.plugin.apply(self.base.as_ref());
        publish_radii(self.effective.as_ref());
        publish_sizes(self.effective.as_ref());
    }
}

static ACTIVE: std::sync::LazyLock<RwLock<Looks>> = std::sync::LazyLock::new(Default::default);

pub(crate) fn set_plugin_style(style: crate::plugin_style::Style) {
    let mut active = ACTIVE.write().unwrap_or_else(|p| p.into_inner());
    if active.plugin != style {
        style.publish_scales();
        active.plugin = style;
        active.publish();
    }
}

pub fn configured_width() -> Option<f32> {
    crate::dev_tokens::value(crate::dev_tokens::TokenSlot::MetricsSidebarWidth).or_else(|| {
        ACTIVE
            .read()
            .unwrap_or_else(|p| p.into_inner())
            .base
            .as_ref()?
            .sidebar_width
    })
}

#[derive(Clone, Debug, Default, PartialEq)]
pub enum ThreadLook {
    #[default]
    Inherit,
    Clear,
    Override(Box<ThemeLook>),
}

impl ThreadLook {
    pub fn from_override(look: Option<ThemeLook>) -> Self {
        match look {
            Some(look) => Self::Override(Box::new(look)),
            None => Self::Clear,
        }
    }
}

thread_local! {
    static THREAD_LOOK: std::cell::RefCell<ThreadLook> =
        const { std::cell::RefCell::new(ThreadLook::Inherit) };
}

pub fn set_thread_look(look: ThreadLook) {
    THREAD_LOOK.with(|cell| *cell.borrow_mut() = look);
}

fn with_look<R>(read: impl FnOnce(Option<&ThemeLook>) -> R) -> R {
    THREAD_LOOK.with(|cell| match &*cell.borrow() {
        ThreadLook::Override(look) => read(Some(look)),
        ThreadLook::Clear => read(None),
        ThreadLook::Inherit => read(
            ACTIVE
                .read()
                .unwrap_or_else(|p| p.into_inner())
                .effective
                .as_ref(),
        ),
    })
}
static RADII_SET: [AtomicU32; 7] = [const { AtomicU32::new(UNTHEMED) }; 7];
static SIZES_SET: [AtomicU32; 7] = [const { AtomicU32::new(UNTHEMED) }; 7];

fn publish_sizes(look: Option<&ThemeLook>) {
    for (index, (_, size)) in TYPE_SIZES.iter().enumerate() {
        let themed = look
            .map(|l| l.sizes[index])
            .filter(|v| (v - size.base_points()).abs() > f32::EPSILON);
        SIZES_SET[index].store(themed.map_or(UNTHEMED, f32::to_bits), Ordering::Relaxed);
    }
}

pub fn themed_points(size: TypeSize) -> Option<f32> {
    let index = TYPE_SIZES.iter().position(|(_, s)| *s == size)?;
    let bits = SIZES_SET[index].load(Ordering::Relaxed);
    (bits != UNTHEMED).then(|| f32::from_bits(bits))
}

pub fn ui_family() -> Option<String> {
    with_look(|look| look?.family.clone())
}

pub fn mono_family() -> String {
    with_look(|look| look.map_or_else(|| MONO_FAMILY.to_owned(), |l| l.mono.clone()))
}
const UNTHEMED: u32 = u32::MAX;

fn publish_radii(look: Option<&ThemeLook>) {
    for (index, (name, base, _)) in RADII.iter().enumerate() {
        let themed = look
            .and_then(|l| l.radii.get(*name).copied())
            .filter(|v| (v - base).abs() > f32::EPSILON);
        RADII_SET[index].store(themed.map_or(UNTHEMED, f32::to_bits), Ordering::Relaxed);
    }
}

pub fn themed_radius(name: &str) -> Option<f32> {
    if let Some(radius) = crate::plugin_overlay::radius(name) {
        return Some(radius);
    }
    let index = RADII.iter().position(|(n, _, _)| *n == name)?;
    let bits = RADII_SET[index].load(Ordering::Relaxed);
    (bits != UNTHEMED).then(|| f32::from_bits(bits))
}

pub fn radius_limits() -> impl Iterator<Item = (&'static str, f32)> {
    RADII.iter().map(|(name, _, max)| (*name, *max))
}

pub fn set_active_look(look: Option<ThemeLook>) -> bool {
    let look = look.filter(|l| *l != ThemeLook::default());
    let mut active = ACTIVE.write().unwrap_or_else(|p| p.into_inner());
    if active.base == look {
        return false;
    }
    active.base = look;
    active.publish();
    crate::theme_file::bump_revision();
    true
}

pub fn active_look() -> Option<ThemeLook> {
    with_look(|look| look.cloned())
}

pub fn hides(part: &str) -> bool {
    with_look(|look| look.is_some_and(|l| l.hidden.iter().any(|h| h == part)))
}

pub fn address_field_bottom() -> bool {
    with_look(|look| look.is_some_and(|l| l.address_field_bottom))
}

pub fn new_tab_at_top() -> Option<bool> {
    with_look(|look| look?.new_tab.as_ref().map(|place| place == "top"))
}

pub fn themed_metrics() -> Option<LookMetrics> {
    crate::dev_tokens::metrics_over(with_look(|look| look.map(|l| l.metrics)))
}

pub fn home_sidebar_width() -> f32 {
    crate::dev_tokens::value(crate::dev_tokens::TokenSlot::MetricsSidebarWidth)
        .or_else(|| with_look(|look| look?.sidebar_width))
        .map_or(crate::layout::DEFAULT_SIDEBAR_WIDTH, f32::round)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn parsed(doc: Value) -> (Option<ThemeLook>, Vec<String>) {
        let mut problems = Vec::new();
        let look = parse_look("t.json", doc.as_object().unwrap(), &mut problems);
        (look, problems)
    }

    #[test]
    fn look_blocks_follow_the_old_rules_and_words() {
        let (look, problems) = parsed(json!({
            "type": {"family": "Avenir Next", "scale": 1.05, "sizes": {"small": 13, "huge": 9}, "weights": {"medium": "600", "bold": 650}},
            "metrics": {"rowHeight": 30, "rowGap": 20, "sidebarWidth": 240, "radius": {"row": 6, "panel": 40}},
            "layout": {"hide": ["navButtons", "toolbar"], "addressField": "bottom", "newTab": "middle"},
            "icons": {"plus": "plus.circle", "Bad": "x", "ok": "Not Ok"}
        }));
        let look = look.expect("a look");
        assert_eq!(look.family.as_deref(), Some("Avenir Next"));
        assert_eq!(look.sizes[3], 13.65);
        assert_eq!(look.sizes[4], 13.65);
        assert_eq!(look.weights[1], "600");
        assert_eq!(look.metrics.row_height, 30.0);
        assert_eq!(look.metrics.row_gap, ROW_GAP);
        assert_eq!(look.sidebar_width, Some(240.0));
        assert_eq!(look.radii["row"], 6.0);
        assert_eq!(look.hidden, vec!["navButtons".to_owned()]);
        assert!(look.address_field_bottom);
        assert_eq!(look.new_tab, None);
        assert_eq!(
            look.icons.get("plus").map(String::as_str),
            Some("plus.circle")
        );
        assert_eq!(
            problems,
            vec![
                "t.json: type.sizes.huge isn't a text size key (badge, tiny, caption, small, body, title, large)",
                "t.json: type.weights.bold must be a weight from \"100\" to \"900\" in steps of 100",
                "t.json: metrics.rowGap must be a number from 0 to 12",
                "t.json: metrics.radius.panel must be a number from 0 to 28",
                "t.json: layout.hide has \"toolbar\", which isn't a part (pinned, newTab, addressField, navButtons, sidebarButton, downloads, profile)",
                "t.json: layout.newTab must be one of top, bottom",
                "t.json: icons has \"Bad\", which isn't an SF Symbol name (lowercase letters, digits and dots)",
                "t.json: icons.ok must be an SF Symbol name (lowercase letters, digits and dots)",
            ]
        );
    }

    #[test]
    fn the_sidebar_returns_to_the_themes_width_or_ardias_default() {
        struct Inherit;
        impl Drop for Inherit {
            fn drop(&mut self) {
                set_thread_look(ThreadLook::Inherit);
            }
        }
        let _inherit = Inherit;
        set_thread_look(ThreadLook::Clear);
        assert_eq!(home_sidebar_width(), crate::layout::DEFAULT_SIDEBAR_WIDTH);
        for (given, home) in [
            (236.0, 236.0),
            (236.4, 236.0),
            (160.0, 160.0),
            (400.0, 400.0),
        ] {
            let (look, problems) = parsed(json!({"metrics": {"sidebarWidth": given}}));
            assert!(problems.is_empty(), "{problems:?}");
            set_thread_look(ThreadLook::from_override(look));
            assert_eq!(home_sidebar_width(), home, "a theme width of {given}");
        }
        let (look, _) = parsed(json!({"metrics": {"rowHeight": 30}}));
        set_thread_look(ThreadLook::from_override(look));
        assert_eq!(home_sidebar_width(), crate::layout::DEFAULT_SIDEBAR_WIDTH);
        for out_of_range in [120.0, 520.0] {
            let (look, problems) =
                parsed(json!({"metrics": {"rowHeight": 30, "sidebarWidth": out_of_range}}));
            assert_eq!(problems.len(), 1, "{problems:?}");
            set_thread_look(ThreadLook::from_override(look));
            assert_eq!(home_sidebar_width(), crate::layout::DEFAULT_SIDEBAR_WIDTH);
        }
    }

    #[test]
    fn no_look_blocks_means_ardias_own_look() {
        assert_eq!(parsed(json!({"dark": {}})).0, None);
        assert_eq!(parsed(json!({"type": {}})).0, None);
    }

    struct ActiveLookGuard {
        _lock: std::sync::MutexGuard<'static, ()>,
    }

    impl Drop for ActiveLookGuard {
        fn drop(&mut self) {
            set_active_look(None);
        }
    }

    fn isolated_active_look() -> ActiveLookGuard {
        static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
        let lock = LOCK.lock().unwrap_or_else(|p| p.into_inner());
        set_active_look(None);
        ActiveLookGuard { _lock: lock }
    }

    #[test]
    fn radii_keep_their_defaults_until_a_theme_sets_them() {
        let _guard = isolated_active_look();
        use crate::tokens::radius;
        assert_eq!(
            [
                radius::badge(),
                radius::control(),
                radius::card(),
                radius::sheet(),
                radius::toolbar(),
                radius::chrome(),
                radius::pinned(),
            ],
            [4.0, 8.0, 12.0, 16.0, 8.0, 10.0, 10.0]
        );
        let (look, _) = parsed(json!({"metrics": {"radius": {"panel": 20, "row": 4}}}));
        assert!(set_active_look(look));
        let themed = (radius::card(), radius::chrome(), radius::control());
        set_active_look(None);
        assert_eq!(themed, (20.0, 4.0, 8.0));
        assert_eq!(radius::card(), 12.0);
    }

    #[test]
    fn the_default_type_scale_is_the_old_apps_and_a_theme_scales_it() {
        let _guard = isolated_active_look();
        let old = [9.0, 10.0, 11.0, 12.0, 13.0, 15.0, 17.0];
        let old_lines = [11.0, 13.0, 14.0, 15.0, 16.0, 20.0, 22.0];
        for (index, (_, size)) in TYPE_SIZES.iter().enumerate() {
            assert_eq!(size.points(), old[index], "{size:?}");
            assert_eq!(size.line_height(), old_lines[index], "{size:?}");
        }
        let (look, _) = parsed(json!({"type": {"scale": 1.2, "sizes": {"body": 14}}}));
        assert!(set_active_look(look));
        let themed = (
            TypeSize::Body.points(),
            TypeSize::Small.points(),
            TypeSize::Body.line_height(),
        );
        set_active_look(None);
        assert_eq!(themed, (16.8, 14.4, 21.0));
        assert_eq!(TypeSize::Body.points(), 13.0);
    }
}
