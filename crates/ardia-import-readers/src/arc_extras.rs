use std::collections::HashMap;
use std::path::Path;

use md5::{Digest, Md5};
use serde_json::{Map, Value, json};

use super::arc_sidebar::bounded_read;
use super::favicons::{
    self, ImportedFavicon, MAXIMUM_PAGES, MAXIMUM_PNG_BYTES, MAXIMUM_TOTAL_BYTES, PNG_SIGNATURE,
};
use super::is_web_url;

pub const ROUTING_FILE: &str = "StorableLinkRouting.json";
pub const ARCHIVE_FILE: &str = "StorableArchiveItems.json";
pub const ICON_CACHE_FOLDER: &str = "SidebarItemsFaviconCache";
pub const PREFERENCES_DOMAIN: &str = "company.thebrowser.Browser";
const THRESHOLD_KEY: &str = "autoArchiveTimeThreshold";
pub const MAXIMUM_ARCHIVED: usize = 1_500;
pub const MAXIMUM_RULES: usize = 1_000;
const MAXIMUM_ARCHIVE_ITEMS: usize = 50_000;
pub const MAXIMUM_TEXT: usize = 2_048;
const MAXIMUM_ID: usize = 128;
const MAXIMUM_URL: usize = 8_192;
const MAXIMUM_TITLE: usize = 1_024;
pub const ROUTING_BYTES: u64 = 4 << 20;
pub const ARCHIVE_BYTES: u64 = 64 << 20;
const PREFERENCES_BYTES: u64 = 4 << 20;
const APPLE_EPOCH_SECONDS: f64 = 978_307_200.0;
const MAXIMUM_MILLIS: f64 = 9.0e15;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DestinationKind {
    Space,
    LittleArc,
    MostRecent,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Destination {
    pub kind: DestinationKind,
    pub space_id: Option<String>,
    pub space_name: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Match {
    Contains,
    Equals,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LinkRule {
    pub id: String,
    pub matching: Match,
    pub text: String,
    pub to: Destination,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Routing {
    pub rules: Vec<LinkRule>,
    pub skipped: usize,
    pub fallback: Option<Destination>,
}

impl Routing {
    pub fn changes_fallback(&self) -> bool {
        self.fallback
            .as_ref()
            .is_some_and(|f| f.kind != DestinationKind::LittleArc || f.space_id.is_some())
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct ArchivedTab {
    pub url: String,
    pub title: String,
    pub custom_title: Option<String>,
    pub archived_at: f64,
    pub space_id: Option<String>,
    pub space_name: Option<String>,
    pub auto: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Archive {
    pub tabs: Vec<ArchivedTab>,
    pub dropped: usize,
    pub clean_up_after_minutes: Option<u32>,
}

fn only(value: Option<&Value>) -> Option<(&String, &Value)> {
    let d = value?.as_object()?;
    if d.len() != 1 {
        return None;
    }
    d.iter().next()
}

fn destination(value: Option<&Value>, spaces: &HashMap<String, String>) -> Option<Destination> {
    let (outer, inner) = only(value)?;
    if outer != "space" && outer != "littleArc" {
        return None;
    }
    let little = outer == "littleArc";
    let (target, payload) = only(inner.get("_0"))?;
    if target == "mostRecent" {
        return Some(Destination {
            kind: if little {
                DestinationKind::LittleArc
            } else {
                DestinationKind::MostRecent
            },
            space_id: None,
            space_name: None,
        });
    }
    if target != "space" {
        return None;
    }
    let id = payload
        .get("_0")?
        .as_str()
        .filter(|id| !id.is_empty() && id.len() <= MAXIMUM_ID)?;
    Some(Destination {
        kind: if little {
            DestinationKind::LittleArc
        } else {
            DestinationKind::Space
        },
        space_id: Some(id.to_owned()),
        space_name: spaces.get(id).cloned(),
    })
}

fn rule_of(rule: &Value, spaces: &HashMap<String, String>) -> Option<LinkRule> {
    let id = rule
        .get("id")?
        .as_str()
        .filter(|id| !id.is_empty() && id.len() <= MAXIMUM_ID)?;
    let to = destination(rule.get("destination"), spaces)?;
    let components = rule.get("sourceComponents")?.as_array()?;
    if components.len() != 1 {
        return None;
    }
    let (kind, url_match) = only(components[0].get("componentType"))?;
    if kind != "urlMatch" {
        return None;
    }
    let url_match = url_match.as_object()?;
    if url_match.len() != 2 {
        return None;
    }
    let (style, _) = only(url_match.get("_0"))?;
    if style != "contains" && style != "matches" {
        return None;
    }
    let raw = url_match.get("_1")?.as_str()?;
    if raw.len() > MAXIMUM_TEXT {
        return None;
    }
    let text = raw.trim();
    if text.is_empty() {
        return None;
    }
    Some(LinkRule {
        id: id.to_owned(),
        matching: if style == "matches" {
            Match::Equals
        } else {
            Match::Contains
        },
        text: text.to_owned(),
        to,
    })
}

pub fn routing(data: &[u8], spaces: &HashMap<String, String>) -> Result<Routing, String> {
    let root: Value = serde_json::from_slice(data)
        .ok()
        .filter(Value::is_object)
        .ok_or_else(|| format!("{ROUTING_FILE} is not Arc's Air Traffic Control file"))?;
    let mut out = Routing {
        fallback: destination(root.get("defaultDestination"), spaces),
        ..Routing::default()
    };
    let candidates = root
        .get("rules")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default();
    for candidate in candidates.iter().take(MAXIMUM_RULES) {
        match rule_of(candidate, spaces) {
            Some(rule) => out.rules.push(rule),
            None => out.skipped += 1,
        }
    }
    out.skipped += candidates.len().saturating_sub(MAXIMUM_RULES);
    Ok(out)
}

pub fn threshold_minutes(threshold: &str) -> Option<u32> {
    Some(match threshold {
        "twelveHours" => 12 * 60,
        "twentyFourHours" => 24 * 60,
        "sevenDays" => 7 * 24 * 60,
        "thirtyDays" => 30 * 24 * 60,
        _ => return None,
    })
}

fn prefix(text: &str, limit: usize) -> String {
    text.chars().take(limit).collect()
}

fn archived(entry: &Value, spaces: &HashMap<String, String>) -> Option<ArchivedTab> {
    let item = entry.get("sidebarItem")?;
    let tab = item.get("data")?.get("tab")?;
    let url = tab
        .get("savedURL")?
        .as_str()
        .filter(|u| u.len() <= MAXIMUM_URL && is_web_url(u))?;
    let at = entry.get("archivedAt")?.as_f64()?;
    let archived_at = (at + APPLE_EPOCH_SECONDS) * 1000.0;
    if !archived_at.is_finite() || archived_at.abs() >= MAXIMUM_MILLIS {
        return None;
    }
    let id = entry
        .get("source")
        .and_then(|s| s.get("space"))
        .and_then(|s| s.get("_0"))
        .and_then(Value::as_str)
        .filter(|id| spaces.contains_key(*id))
        .map(str::to_owned);
    Some(ArchivedTab {
        url: url.to_owned(),
        title: prefix(
            tab.get("savedTitle")
                .and_then(Value::as_str)
                .unwrap_or_default(),
            MAXIMUM_TITLE,
        ),
        custom_title: item
            .get("title")
            .and_then(Value::as_str)
            .filter(|t| !t.is_empty())
            .map(|t| prefix(t, MAXIMUM_TITLE)),
        archived_at,
        space_name: id.as_ref().and_then(|id| spaces.get(id).cloned()),
        space_id: id,
        auto: entry.get("reason").and_then(Value::as_str) == Some("auto"),
    })
}

pub fn archive(
    data: Option<&[u8]>,
    threshold: Option<&str>,
    spaces: &HashMap<String, String>,
) -> Result<Archive, String> {
    let mut out = Archive {
        clean_up_after_minutes: threshold.and_then(threshold_minutes),
        ..Archive::default()
    };
    let Some(data) = data else {
        return Ok(out);
    };
    let root: Value = serde_json::from_slice(data)
        .ok()
        .filter(Value::is_object)
        .ok_or_else(|| format!("{ARCHIVE_FILE} is not Arc's archive"))?;
    let entries: Vec<&Value> = root
        .get("items")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|v| v.is_object())
        .collect();
    out.dropped = entries.len().saturating_sub(MAXIMUM_ARCHIVE_ITEMS);
    out.tabs = entries
        .iter()
        .take(MAXIMUM_ARCHIVE_ITEMS)
        .filter_map(|e| archived(e, spaces))
        .collect();
    out.tabs
        .sort_by(|a, b| b.archived_at.total_cmp(&a.archived_at));
    if out.tabs.len() > MAXIMUM_ARCHIVED {
        out.dropped += out.tabs.len() - MAXIMUM_ARCHIVED;
        out.tabs.truncate(MAXIMUM_ARCHIVED);
    }
    Ok(out)
}

pub fn preferences_file(home: &Path) -> std::path::PathBuf {
    home.join("Library/Preferences")
        .join(format!("{PREFERENCES_DOMAIN}.plist"))
}

pub fn threshold(preferences: &Path) -> Option<String> {
    let folder = preferences.parent()?;
    let data = bounded_read(preferences, folder, PREFERENCES_BYTES)?;
    let plist = super::plist::parse_binary(&data)?;
    plist.get(THRESHOLD_KEY)?.as_str().map(str::to_owned)
}

pub fn icon_file_name(item_id: &str) -> String {
    Md5::digest(item_id.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

pub fn cached_favicons(
    folder: &Path,
    root: &Path,
    items: &HashMap<String, String>,
    pages: &[String],
    known: &[ImportedFavicon],
) -> Vec<ImportedFavicon> {
    let icons: HashMap<&str, &str> = known
        .iter()
        .rev()
        .map(|f| (f.page.as_str(), f.icon.as_str()))
        .collect();
    let mut seen = std::collections::HashSet::new();
    let mut total = 0;
    let mut out = Vec::new();
    for page in pages {
        if !is_web_url(page) || !seen.insert(page.as_str()) {
            continue;
        }
        if seen.len() > MAXIMUM_PAGES || total >= MAXIMUM_TOTAL_BYTES {
            break;
        }
        let Some(id) = items.get(page) else {
            continue;
        };
        let Some(icon) = icons
            .get(page.as_str())
            .map(|i| (*i).to_owned())
            .or_else(|| favicons::origin(page).map(|o| format!("{o}/favicon.ico")))
        else {
            continue;
        };
        let file = folder.join(icon_file_name(id));
        let Some(png) = bounded_read(&file, root, MAXIMUM_PNG_BYTES as u64)
            .filter(|p| p.starts_with(&PNG_SIGNATURE))
        else {
            continue;
        };
        let encoded = base64::Engine::encode(&base64::engine::general_purpose::STANDARD, &png);
        total += encoded.len();
        if total > MAXIMUM_TOTAL_BYTES {
            break;
        }
        out.push(ImportedFavicon {
            page: page.clone(),
            icon,
            png: encoded,
        });
    }
    out
}

pub const GLYPH_EMOJI: [(&str, &str); 60] = [
    ("star", "⭐"),
    ("bookmark", "🔖"),
    ("heart", "❤️"),
    ("flag", "🚩"),
    ("flash", "⚡"),
    ("triangle", "🔺"),
    ("medical", "✳️"),
    ("notifications", "🔔"),
    ("bulb", "💡"),
    ("shapes", "🔷"),
    ("grid", "🔲"),
    ("apps", "🧩"),
    ("layers", "📑"),
    ("server", "🗄️"),
    ("albums", "🗃️"),
    ("copy", "📋"),
    ("folder", "📁"),
    ("fileTrayFull", "📥"),
    ("calendar", "📅"),
    ("mail", "✉️"),
    ("checkbox", "☑️"),
    ("document", "📄"),
    ("book", "📖"),
    ("chatBubbleEllipses", "💬"),
    ("people", "👥"),
    ("terminal", "💻"),
    ("construction", "🛠️"),
    ("square", "⬛"),
    ("egg", "🥚"),
    ("ellipse", "⚫"),
    ("moon", "🌙"),
    ("sunny", "☀️"),
    ("planet", "🪐"),
    ("leaf", "🍃"),
    ("cloud", "☁️"),
    ("paw", "🐾"),
    ("bag", "🛍️"),
    ("gift", "🎁"),
    ("bed", "🛏️"),
    ("restaurant", "🍴"),
    ("barbell", "🏋️"),
    ("airplane", "✈️"),
    ("musicalNote", "🎵"),
    ("colorPallete", "🎨"),
    ("video", "🎥"),
    ("bandage", "🩹"),
    ("code", "🧑‍💻"),
    ("baseball", "⚾"),
    ("cloudOutline", "🌥️"),
    ("map", "🗺️"),
    ("bonfire", "🔥"),
    ("pizza", "🍕"),
    ("skull", "💀"),
    ("receipt", "🧾"),
    ("thumbsUp", "👍"),
    ("train", "🚆"),
    ("rss", "📡"),
    ("search", "🔍"),
    ("github", "🐙"),
    ("briefcase", "💼"),
];

pub const UNKNOWN_GLYPH_EMOJI: &str = "🗂️";

pub fn glyph_emoji(icon: &str) -> &'static str {
    GLYPH_EMOJI
        .iter()
        .find(|(name, _)| *name == icon)
        .map_or(UNKNOWN_GLYPH_EMOJI, |(_, e)| e)
}

const MAX_THEME_JSON: usize = 64 * 1024;

fn obj(v: Option<&Value>) -> Option<&Map<String, Value>> {
    v?.as_object()
}

fn payload(v: Option<&Value>) -> Option<&Value> {
    obj(v)?.get("_0")
}

fn num(v: Option<&Value>) -> Option<f64> {
    v?.as_f64().filter(|n| n.is_finite())
}

fn arc_color(v: &Value) -> Option<Value> {
    let c = v.as_object()?;
    let (r, g, b) = (
        num(c.get("red"))?,
        num(c.get("green"))?,
        num(c.get("blue"))?,
    );
    Some(json!({ "r": r, "g": g, "b": b, "a": num(c.get("alpha")).unwrap_or(1.0) }))
}

fn appearance(v: Option<&Value>) -> Option<&'static str> {
    match v?.as_str()? {
        "light" => Some("light"),
        "dark" => Some("dark"),
        _ => None,
    }
}

fn window_mode(v: Option<&Value>) -> Option<&'static str> {
    let wrapper = obj(v)?;
    if let Some(single) = appearance(payload(wrapper.get("single"))) {
        return Some(single);
    }
    let based = obj(wrapper.get("appearanceBased"))?;
    let (light, dark) = (
        appearance(based.get("light"))?,
        appearance(based.get("dark"))?,
    );
    Some(if light == dark { light } else { "auto" })
}

fn parse_look(background: Option<&Value>) -> Option<(Value, Option<Value>)> {
    let kind = obj(payload(
        obj(obj(background)?.get("style")).and_then(|s| s.get("color")),
    ))?;
    let gradient = obj(payload(kind.get("blendedGradient")));
    let single = obj(payload(kind.get("blendedSingleColor")));
    let basic = obj(payload(kind.get("basicColor")));
    let config = gradient.or(single).or(basic)?;
    let colors: Vec<Value> = if let Some(gradient) = gradient {
        let take = |key: &str| -> Vec<Value> {
            gradient
                .get(key)
                .and_then(Value::as_array)
                .map(|a| a.iter().take(2).filter_map(arc_color).collect())
                .unwrap_or_default()
        };
        let base = take("baseColors");
        let overlay = take("overlayColors");
        match (overlay.get(1), base.first()) {
            (Some(third), Some(first)) => {
                let mut out = if base.len() == 1 {
                    vec![first.clone(), first.clone()]
                } else {
                    base.clone()
                };
                out.push(third.clone());
                out
            }
            _ => base,
        }
    } else {
        config
            .get("color")
            .and_then(arc_color)
            .into_iter()
            .collect()
    };
    if colors.is_empty() {
        return None;
    }
    let modifiers = obj(config.get("modifiers"));
    let texture = modifiers
        .and_then(|m| m.get("overlay"))
        .and_then(Value::as_str)
        .filter(|t| ardia_theme::profile_theme::ThemeTexture::from_key(t).is_some())
        .unwrap_or("grain");
    let stops: Vec<Value> = colors
        .into_iter()
        .map(|color| {
            let theme_color = ardia_theme::profile_theme::ThemeColor::new(
                color["r"].as_f64().unwrap_or(0.0),
                color["g"].as_f64().unwrap_or(0.0),
                color["b"].as_f64().unwrap_or(0.0),
                color["a"].as_f64().unwrap_or(1.0),
            );
            let (x, y) = ardia_theme::profile_theme::pad_position(theme_color);
            json!({ "color": color, "x": x, "y": y })
        })
        .collect();
    Some((
        json!({
            "stops": stops,
            "intensity": num(modifiers.and_then(|m| m.get("intensityFactor"))).unwrap_or(1.0),
            "grain": if basic.is_some() { 0.0 } else { num(modifiers.and_then(|m| m.get("noiseFactor"))).unwrap_or(0.0) },
            "texture": texture,
            "translucency": if basic.is_some() { 0.0 } else { 1.0 },
        }),
        config.get("translucencyStyle").cloned(),
    ))
}

pub fn parse_theme(input: &str) -> Option<ardia_theme::profile_theme::ProfileTheme> {
    if input.len() > MAX_THEME_JSON {
        return None;
    }
    let theme: Value = serde_json::from_str(input).ok()?;
    let background = obj(theme.get("background"))?;
    let single = parse_look(payload(background.get("single")));
    let based = obj(background.get("appearanceBased"));
    let light = single
        .clone()
        .or_else(|| parse_look(based.and_then(|b| b.get("light"))));
    let dark = if single.is_some() {
        None
    } else {
        parse_look(based.and_then(|b| b.get("dark")))
    };
    let main = light.clone().or_else(|| dark.clone())?;
    let forced = window_mode(theme.get("windowAppearance"));
    let mode = forced.unwrap_or(match (&light, &dark) {
        (Some(_), Some(_)) => "auto",
        _ => appearance(main.1.as_ref()).unwrap_or("auto"),
    });
    let base = if mode == "dark" {
        dark.clone().unwrap_or(main.clone())
    } else {
        main.clone()
    };
    let mut out = base.0;
    out["mode"] = json!(mode);
    if let (Some(_), Some(dark)) = (&light, &dark)
        && mode == "auto"
    {
        out["dark"] = dark.0.clone();
    }
    ardia_theme::profile_theme::ProfileTheme::sanitize(&out)
}

const MAX_THEME_DEPTH: usize = 12;
const MAX_THEME_ARRAY: usize = 4;
const MAX_THEME_KEYS: usize = 32;
const MAX_THEME_STRING: usize = 256;
const MAX_THEME_NODES: i64 = 2_048;

struct Budget {
    nodes: i64,
    bytes: i64,
}

impl Budget {
    fn spend(&mut self, nodes: i64, bytes: i64) -> bool {
        self.nodes -= nodes;
        self.bytes -= bytes;
        self.nodes >= 0 && self.bytes >= 0
    }
}

fn bounded_value(value: &Value, depth: usize, budget: &mut Budget) -> Option<Value> {
    if depth >= MAX_THEME_DEPTH || !budget.spend(1, 8) {
        return None;
    }
    match value {
        Value::Object(d) => {
            if d.len() > MAX_THEME_KEYS {
                return None;
            }
            let mut keys: Vec<&String> = d.keys().collect();
            keys.sort();
            let mut out = Map::new();
            for key in keys {
                if key.len() > MAX_THEME_STRING || !budget.spend(0, key.len() as i64) {
                    return None;
                }
                if let Some(v) = bounded_value(&d[key], depth + 1, budget) {
                    out.insert(key.clone(), v);
                }
                if budget.nodes < 0 || budget.bytes < 0 {
                    return None;
                }
            }
            Some(Value::Object(out))
        }
        Value::Array(a) => {
            let mut out = Vec::new();
            for item in a.iter().take(MAX_THEME_ARRAY) {
                if let Some(v) = bounded_value(item, depth + 1, budget) {
                    out.push(v);
                }
                if budget.nodes < 0 || budget.bytes < 0 {
                    return None;
                }
            }
            Some(Value::Array(out))
        }
        Value::String(s) => {
            let mut cut = s.len().min(MAX_THEME_STRING);
            while !s.is_char_boundary(cut) {
                cut -= 1;
            }
            budget
                .spend(0, cut as i64)
                .then(|| Value::String(s[..cut].to_owned()))
        }
        Value::Number(_) | Value::Bool(_) => Some(value.clone()),
        Value::Null => None,
    }
}

pub fn bounded_theme(value: Option<&Value>) -> Option<String> {
    let mut budget = Budget {
        nodes: MAX_THEME_NODES,
        bytes: MAX_THEME_JSON as i64,
    };
    let out = bounded_value(value?, 0, &mut budget)?;
    if budget.nodes < 0 || budget.bytes < 0 {
        return None;
    }
    let text = serde_json::to_string(&out).ok()?;
    (text.len() <= MAX_THEME_JSON).then_some(text)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{fixture, support};

    fn spaces() -> HashMap<String, String> {
        [
            ("S-PERSONAL", "Personal"),
            ("S-WORK", "Work"),
            ("S-UNTITLED", "Space 1"),
        ]
        .iter()
        .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
        .collect()
    }

    #[test]
    fn air_traffic_rules_keep_their_order_match_and_destination() {
        let r = routing(
            &std::fs::read(support("Arc/StorableLinkRouting.json")).unwrap(),
            &spaces(),
        )
        .unwrap();
        assert_eq!(
            r.rules.iter().map(|r| r.text.as_str()).collect::<Vec<_>>(),
            vec![
                "meet.google.com",
                "jira.example/browse",
                "https://www.docs.example/",
                "calendar.example",
                "gone.example"
            ]
        );
        assert_eq!(
            r.rules.iter().map(|r| r.matching).collect::<Vec<_>>(),
            vec![
                Match::Contains,
                Match::Contains,
                Match::Contains,
                Match::Equals,
                Match::Contains
            ]
        );
        assert_eq!(r.rules[1].to.space_name.as_deref(), Some("Work"));
        assert_eq!(r.rules[3].to.kind, DestinationKind::LittleArc);
        assert_eq!(r.rules[4].to.space_name, None);
        assert_eq!(r.skipped, 4);
        assert!(r.changes_fallback());
    }

    #[test]
    fn little_arc_as_the_default_leaves_the_fallback_alone() {
        let r = routing(
            br#"{"rules": [], "defaultDestination": {"littleArc": {"_0": {"mostRecent": {}}}}, "version": 1}"#,
            &spaces(),
        )
        .unwrap();
        assert!(!r.changes_fallback());
        assert!(routing(b"[1]", &spaces()).is_err());
        let ok = r#"{"id": "R-1", "destination": {"space": {"_0": {"mostRecent": {}}}}, "sourceComponents": [{"componentType": {"urlMatch": {"_0": {"contains": {}}, "_1": "a.example"}}}]}"#;
        let many = vec![ok; MAXIMUM_RULES + 5].join(",");
        let capped = routing(format!(r#"{{"rules": [{many}]}}"#).as_bytes(), &spaces()).unwrap();
        assert_eq!((capped.rules.len(), capped.skipped), (MAXIMUM_RULES, 5));
    }

    #[test]
    fn the_archive_keeps_web_tabs_newest_first_with_their_space_and_threshold() {
        let threshold = threshold(&preferences_file(&fixture("home")));
        assert_eq!(threshold.as_deref(), Some("sevenDays"));
        let a = archive(
            Some(&std::fs::read(support("Arc/StorableArchiveItems.json")).unwrap()),
            threshold.as_deref(),
            &spaces(),
        )
        .unwrap();
        assert_eq!(a.clean_up_after_minutes, Some(7 * 24 * 60));
        assert_eq!(
            a.tabs.iter().map(|t| t.url.as_str()).collect::<Vec<_>>(),
            vec![
                "https://ghost.example/",
                "https://little.example/",
                "https://report.example/q3",
                "https://old-news.example/"
            ]
        );
        assert_eq!(a.tabs[2].custom_title.as_deref(), Some("Report"));
        assert!(a.tabs[3].auto);
        assert_eq!(
            archive(None, Some("twelveHours"), &spaces())
                .unwrap()
                .clean_up_after_minutes,
            Some(720)
        );
    }

    #[test]
    fn arc_themes_become_profile_themes() {
        for file in ["single-orange.json", "green-pink.json", "blue-teal.json"] {
            let text = std::fs::read_to_string(fixture(&format!("arc-themes/{file}"))).unwrap();
            assert!(parse_theme(&text).is_some(), "{file}");
        }
        assert!(parse_theme("{}").is_none());
        assert_eq!(glyph_emoji("star"), "⭐");
        assert_eq!(glyph_emoji("nope"), UNKNOWN_GLYPH_EMOJI);
    }

    #[test]
    fn archive_drops_overflowing_timestamps_and_malformed_entries() {
        let doc = json!({
            "items": [
                {
                    "archivedAt": 1e308,
                    "sidebarItem": { "data": { "tab": { "savedURL": "https://huge.example/", "savedTitle": "Huge" } } }
                },
                {
                    "archivedAt": 1e20,
                    "sidebarItem": { "data": { "tab": { "savedURL": "https://far.example/", "savedTitle": "Far" } } }
                },
                {
                    "archivedAt": 700000000.0,
                    "sidebarItem": { "data": { "tab": { "savedURL": "https://ok.example/", "savedTitle": "Ok" } } }
                },
                "not-an-object",
                null
            ]
        });
        let parsed = archive(Some(&serde_json::to_vec(&doc).unwrap()), None, &spaces()).unwrap();
        assert_eq!(parsed.tabs.len(), 1);
        assert_eq!(parsed.tabs[0].url, "https://ok.example/");
        assert!(parsed.tabs[0].archived_at.is_finite());
        assert!(archive(Some(b"{"), None, &spaces()).is_err());
        assert!(routing(b"{", &spaces()).is_err());
    }
}
