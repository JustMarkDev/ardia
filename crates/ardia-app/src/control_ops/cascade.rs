use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;

use regex::Regex;
use serde_json::{Map, Value, json};

use super::source_maps::{safe_whole, text, utf16_slice};

pub const MAX_PROPERTIES: usize = 64;
const MAX_RULES: usize = 2000;
const MAX_INHERITED: usize = 32;
pub const MAX_OVERRIDDEN_PER_PROPERTY: usize = 32;
pub const MAX_OVERRIDDEN_TOTAL: usize = 512;
pub const SELECTOR_LIMIT: usize = 1024;

const INHERITED: &[&str] = &[
    "color",
    "cursor",
    "direction",
    "visibility",
    "quotes",
    "white-space",
    "word-spacing",
    "letter-spacing",
    "line-height",
    "text-align",
    "text-indent",
    "text-transform",
    "text-shadow",
    "tab-size",
    "writing-mode",
    "hyphens",
    "overflow-wrap",
    "word-break",
    "list-style",
    "list-style-type",
    "list-style-position",
    "list-style-image",
    "caption-side",
    "border-collapse",
    "border-spacing",
    "empty-cells",
    "orphans",
    "widows",
    "font",
    "font-family",
    "font-size",
    "font-style",
    "font-weight",
    "font-variant",
    "font-stretch",
    "font-feature-settings",
    "font-kerning",
    "font-size-adjust",
    "font-synthesis",
    "font-optical-sizing",
    "font-variation-settings",
    "text-rendering",
    "-webkit-font-smoothing",
    "color-scheme",
    "accent-color",
    "caret-color",
    "pointer-events",
    "user-select",
    "image-rendering",
    "text-underline-position",
    "text-decoration-skip-ink",
    "paint-order",
    "fill",
    "fill-opacity",
    "fill-rule",
    "stroke",
    "stroke-width",
    "stroke-opacity",
    "stroke-linecap",
    "stroke-linejoin",
    "stroke-miterlimit",
    "stroke-dasharray",
    "stroke-dashoffset",
    "marker",
    "marker-start",
    "marker-mid",
    "marker-end",
    "clip-rule",
    "shape-rendering",
    "color-interpolation",
    "color-interpolation-filters",
    "color-rendering",
    "text-anchor",
    "glyph-orientation-vertical",
];

type Specificity = [i64; 3];

#[derive(Clone, Debug, Default)]
pub struct SheetHeader {
    pub url: Option<String>,
    pub start_line: i64,
    pub start_column: i64,
    pub is_inline: bool,
}

fn field<'a>(value: Option<&'a Value>, key: &str) -> Option<&'a Value> {
    value.and_then(Value::as_object).and_then(|f| f.get(key))
}

fn list(value: Option<&Value>) -> &[Value] {
    value.and_then(Value::as_array).map_or(&[], Vec::as_slice)
}

pub fn property_key(name: &str) -> String {
    if name.starts_with("--") {
        name.to_owned()
    } else {
        name.to_lowercase()
    }
}

pub fn is_inherited(property: &str) -> bool {
    property.starts_with("--") || INHERITED.contains(&property)
}

fn rx(pattern: &str) -> Regex {
    Regex::new(pattern).expect("cascade pattern")
}

static ESCAPE: LazyLock<Regex> = LazyLock::new(|| rx(r"\\."));
static QUOTED: LazyLock<Regex> = LazyLock::new(|| rx(r#""[^"]*"|'[^']*'"#));
static WHERE: LazyLock<Regex> = LazyLock::new(|| rx(r":(?:where)\((?:[^()]|\([^()]*\))*\)"));
static IDS: LazyLock<Regex> = LazyLock::new(|| rx(r"#[A-Za-z0-9_-]+"));
static ELEMENTS: LazyLock<Regex> = LazyLock::new(|| rx(r"::[A-Za-z0-9_-]+"));
static PSEUDO_ELEMENT_CALL: LazyLock<Regex> = LazyLock::new(|| rx(r"::[A-Za-z0-9_-]+(\([^)]*\))?"));
static CLASSES: LazyLock<Regex> =
    LazyLock::new(|| rx(r"\.[A-Za-z0-9_-]+|\[[^\]]*\]|:[A-Za-z0-9_-]+"));
static NOT_TYPES: LazyLock<Regex> = LazyLock::new(|| {
    rx(r"::?[A-Za-z0-9_-]+(\([^)]*\))?|#[A-Za-z0-9_-]+|\.[A-Za-z0-9_-]+|\[[^\]]*\]")
});
static TYPES: LazyLock<Regex> = LazyLock::new(|| rx(r"(?:^|[\s>+~(,])([a-zA-Z][A-Za-z0-9_-]*)"));

pub fn estimate_specificity(selector: &str) -> Specificity {
    let stripped = ESCAPE.replace_all(selector, "_");
    let stripped = QUOTED.replace_all(&stripped, "");
    let stripped = WHERE.replace_all(&stripped, "").into_owned();
    let ids = IDS.find_iter(&stripped).count() as i64;
    let elements = ELEMENTS.find_iter(&stripped).count() as i64;
    let classes = CLASSES
        .find_iter(&PSEUDO_ELEMENT_CALL.replace_all(&stripped, " "))
        .count() as i64;
    let types = TYPES
        .find_iter(&NOT_TYPES.replace_all(&stripped, " "))
        .count() as i64
        + elements;
    [ids, classes, types]
}

fn compare(a: Specificity, b: Specificity) -> std::cmp::Ordering {
    a.cmp(&b)
}

fn specificity_of(rule: &Value, matching: Option<&Value>) -> (String, Specificity) {
    let selectors = list(field(field(Some(rule), "selectorList"), "selectors"));
    let picked: Vec<&Value> = list(matching)
        .iter()
        .filter_map(|i| safe_whole(Some(i)).and_then(|i| selectors.get(i as usize)))
        .filter(|s| s.is_object())
        .collect();
    let pool: Vec<&Value> = if picked.is_empty() {
        selectors.iter().filter(|s| s.is_object()).collect()
    } else {
        picked
    };
    let mut best: Option<(String, Specificity)> = None;
    for selector in pool {
        let selector_text = text(field(Some(selector), "text"), 1024).unwrap_or_default();
        let given = field(Some(selector), "specificity");
        let parts = (
            safe_whole(field(given, "a")),
            safe_whole(field(given, "b")),
            safe_whole(field(given, "c")),
        );
        let specificity = match parts {
            (Some(a), Some(b), Some(c)) => [a, b, c],
            _ => estimate_specificity(&selector_text),
        };
        if best
            .as_ref()
            .is_none_or(|(_, known)| compare(specificity, *known).is_gt())
        {
            best = Some((selector_text, specificity));
        }
    }
    best.unwrap_or_else(|| {
        (
            text(field(field(Some(rule), "selectorList"), "text"), 1024).unwrap_or_default(),
            [0, 0, 0],
        )
    })
}

#[derive(Clone)]
struct Entry {
    style: Value,
    origin: String,
    selector: String,
    specificity: Option<Specificity>,
    inline: bool,
    layer: Option<String>,
    condition_active: bool,
}

#[derive(Clone)]
struct Candidate {
    value: String,
    important: bool,
    origin: String,
    selector: String,
    specificity: Option<Specificity>,
    source: Value,
    source_inline: bool,
    inherited_from: i64,
    shorthand: Option<String>,
    order: i64,
    active: bool,
    invalid: bool,
    disabled: bool,
    condition_active: bool,
    layer_rank: i64,
}

impl Candidate {
    fn declaration(&self) -> Map<String, Value> {
        let mut out = Map::new();
        out.insert("value".into(), json!(self.value));
        out.insert("important".into(), json!(self.important));
        out.insert("origin".into(), json!(self.origin));
        out.insert("selector".into(), json!(self.selector));
        out.insert("specificity".into(), json!(self.specificity));
        out.insert("source".into(), self.source.clone());
        out.insert("inheritedFrom".into(), json!(self.inherited_from));
        out.insert("shorthand".into(), json!(self.shorthand));
        out
    }

    fn element_style(&self) -> bool {
        self.source_inline && self.selector == "element.style"
    }
}

fn source_of(
    style: &Value,
    prop: &Value,
    headers: &HashMap<String, SheetHeader>,
    inline: bool,
) -> (Value, bool) {
    let sheet = text(field(Some(style), "styleSheetId"), 256);
    let header = sheet
        .as_ref()
        .filter(|s| !s.is_empty())
        .and_then(|s| headers.get(s));
    let range = field(Some(prop), "range").or_else(|| field(Some(style), "range"));
    let line = safe_whole(field(range, "startLine"));
    let column = safe_whole(field(range, "startColumn"));
    let inline = inline || header.is_some_and(|h| h.is_inline);
    let url = header
        .and_then(|h| h.url.clone())
        .map(|u| utf16_slice(&u, 2048))
        .filter(|u| !u.is_empty());
    let source = json!({
        "styleSheetId": sheet,
        "url": url,
        "line": line.map(|l| l + 1 + header.map_or(0, |h| h.start_line)),
        "column": column.map(|c| c + 1 + if line == Some(0) { header.map_or(0, |h| h.start_column) } else { 0 }),
        "inline": inline,
    });
    (source, inline)
}

struct Found<'a> {
    prop: &'a Value,
    value: String,
    shorthand: Option<String>,
}

fn declarations_for<'a>(style: &'a Value, property: &str) -> Vec<Found<'a>> {
    let props = list(field(Some(style), "cssProperties"));
    let longhand_named = |prop: &Value| {
        list(field(Some(prop), "longhandProperties"))
            .iter()
            .any(|longhand| {
                property_key(&text(field(Some(longhand), "name"), 256).unwrap_or_default())
                    == property
            })
    };
    let expanded_here = props.iter().any(longhand_named);
    let mut found = Vec::new();
    for prop in props {
        let Some(name) = text(field(Some(prop), "name"), 256) else {
            continue;
        };
        if property_key(&name) == property {
            if !(expanded_here && field(Some(prop), "implicit") == Some(&Value::Bool(true))) {
                found.push(Found {
                    prop,
                    value: text(field(Some(prop), "value"), 2048).unwrap_or_default(),
                    shorthand: None,
                });
            }
            continue;
        }
        for longhand in list(field(Some(prop), "longhandProperties")) {
            if let Some(long_name) = text(field(Some(longhand), "name"), 256)
                && property_key(&long_name) == property
            {
                found.push(Found {
                    prop,
                    value: text(field(Some(longhand), "value"), 2048).unwrap_or_default(),
                    shorthand: Some(property_key(&name)),
                });
            }
        }
    }
    found
}

fn candidates_of(
    styles: &[Entry],
    property: &str,
    headers: &HashMap<String, SheetHeader>,
    inherited_from: i64,
    start: i64,
) -> Vec<Candidate> {
    let mut ranks: HashMap<&str, i64> = HashMap::new();
    for (i, entry) in styles.iter().enumerate() {
        if let Some(layer) = &entry.layer {
            ranks.entry(layer.as_str()).or_insert(i as i64);
        }
    }
    let mut out = Vec::new();
    let mut order = start;
    for entry in styles {
        for found in declarations_for(&entry.style, property) {
            order += 1;
            let disabled = field(Some(found.prop), "disabled") == Some(&Value::Bool(true));
            let invalid = field(Some(found.prop), "parsedOk") == Some(&Value::Bool(false));
            let (source, source_inline) =
                source_of(&entry.style, found.prop, headers, entry.inline);
            out.push(Candidate {
                value: found.value,
                important: field(Some(found.prop), "important") == Some(&Value::Bool(true)),
                origin: entry.origin.clone(),
                selector: entry.selector.clone(),
                specificity: entry.specificity,
                source,
                source_inline,
                inherited_from,
                shorthand: found.shorthand,
                order,
                active: !disabled && !invalid && entry.condition_active,
                invalid,
                disabled,
                condition_active: entry.condition_active,
                layer_rank: entry
                    .layer
                    .as_deref()
                    .and_then(|l| ranks.get(l).copied())
                    .unwrap_or(i64::MAX),
            });
        }
    }
    out
}

pub fn registered_inheritance(matched: &Value) -> HashMap<String, bool> {
    let mut registered = HashMap::new();
    for rule in list(field(Some(matched), "cssPropertyRules"))
        .iter()
        .take(MAX_RULES)
    {
        let Some(name) = text(field(field(Some(rule), "propertyName"), "text"), 256)
            .filter(|n| n.starts_with("--"))
        else {
            continue;
        };
        let last = list(field(field(Some(rule), "style"), "cssProperties"))
            .iter()
            .rev()
            .find(|p| text(field(Some(p), "name"), 64).as_deref() == Some("inherits"));
        if let Some(last) = last {
            let value = text(field(Some(last), "value"), 16);
            registered.insert(
                name,
                value.map(|v| v.trim().to_owned()).as_deref() != Some("false"),
            );
        }
    }
    registered
}

fn important_rank(origin: &str) -> i64 {
    match origin {
        "user-agent" => 3,
        "injected" => 2,
        _ => 1,
    }
}

fn beats_important(c: &Candidate, winner: &Candidate) -> bool {
    let rank = important_rank(&c.origin) - important_rank(&winner.origin);
    if rank != 0 {
        return rank > 0;
    }
    if c.element_style() != winner.element_style() {
        return c.element_style();
    }
    if c.layer_rank != winner.layer_rank {
        return c.layer_rank < winner.layer_rank;
    }
    c.order > winner.order
}

fn pick_winner(candidates: &[Candidate]) -> Option<usize> {
    let active: Vec<usize> = (0..candidates.len())
        .filter(|i| candidates[*i].active)
        .collect();
    let important: Vec<usize> = active
        .iter()
        .copied()
        .filter(|i| candidates[*i].important)
        .collect();
    let pool = if important.is_empty() {
        &active
    } else {
        &important
    };
    let mut winner: Option<usize> = None;
    for &i in pool {
        let better = match winner {
            None => true,
            Some(w) if !important.is_empty() => beats_important(&candidates[i], &candidates[w]),
            Some(w) => candidates[i].order > candidates[w].order,
        };
        if better {
            winner = Some(i);
        }
    }
    winner
}

fn reason_against(loser: &Candidate, winner: &Candidate) -> &'static str {
    if loser.disabled {
        return "disabled";
    }
    if loser.invalid {
        return "invalid value";
    }
    if !loser.condition_active {
        return "its @media or @supports condition doesn't apply";
    }
    if winner.important && !loser.important {
        return "the winner is !important";
    }
    if loser.inherited_from > 0 && winner.inherited_from == 0 {
        return "declared on the element itself";
    }
    if loser.inherited_from > winner.inherited_from {
        return "inherited from a closer ancestor";
    }
    if winner.source_inline
        && winner.selector == "element.style"
        && loser.selector != "element.style"
    {
        return "inline style wins";
    }
    if loser.important
        && winner.important
        && important_rank(&winner.origin) > important_rank(&loser.origin)
    {
        return "a higher-priority origin's !important";
    }
    if loser.important && winner.important && winner.layer_rank < loser.layer_rank {
        return "an earlier @layer's !important wins";
    }
    if !loser.important && !winner.important && winner.layer_rank > loser.layer_rank {
        return "a later @layer wins";
    }
    if loser.origin != winner.origin && loser.origin == "user-agent" {
        return "browser default overridden by the page";
    }
    if let (Some(l), Some(w)) = (loser.specificity, winner.specificity)
        && compare(l, w).is_lt()
    {
        return "lower specificity";
    }
    "earlier in the cascade"
}

fn condition_active(rule: &Value) -> bool {
    for media in list(field(Some(rule), "media")) {
        let queries = list(field(Some(media), "mediaList"));
        if !queries.is_empty()
            && !queries
                .iter()
                .any(|q| field(Some(q), "active") != Some(&Value::Bool(false)))
        {
            return false;
        }
    }
    !list(field(Some(rule), "supports"))
        .iter()
        .any(|s| field(Some(s), "active") == Some(&Value::Bool(false)))
}

fn layer_of(rule: &Value, position: usize) -> Option<String> {
    let layers = list(field(Some(rule), "layers"));
    if layers.is_empty() {
        return None;
    }
    Some(
        layers
            .iter()
            .enumerate()
            .map(|(depth, layer)| {
                if let Some(name) = text(field(Some(layer), "text"), 256).filter(|n| !n.is_empty())
                {
                    return name;
                }
                let range = field(Some(layer), "range");
                let sheet = text(field(Some(layer), "styleSheetId"), 256);
                match (
                    sheet,
                    safe_whole(field(range, "startLine")),
                    safe_whole(field(range, "startColumn")),
                ) {
                    (Some(sheet), Some(line), Some(column)) => {
                        format!("<anonymous {sheet}:{line}:{column}>")
                    }
                    _ => format!("<anonymous {position}:{depth}>"),
                }
            })
            .collect::<Vec<_>>()
            .join("."),
    )
}

fn styles_of_level(level: &Value, with_attributes: bool) -> Vec<Entry> {
    let mut styles = Vec::new();
    let attributes = field(Some(level), "attributesStyle").filter(|a| a.is_object());
    let presentational = attributes.filter(|_| with_attributes).map(|a| Entry {
        style: a.clone(),
        origin: "regular".into(),
        selector: "presentational attributes".into(),
        specificity: Some([0, 0, 0]),
        inline: false,
        layer: None,
        condition_active: true,
    });
    let mut placed = presentational.is_none();
    for (position, matched) in list(field(Some(level), "matchedCSSRules"))
        .iter()
        .take(MAX_RULES)
        .enumerate()
    {
        let Some(rule) = field(Some(matched), "rule").filter(|r| r.is_object()) else {
            continue;
        };
        let origin = text(field(Some(rule), "origin"), 32).unwrap_or_else(|| "regular".into());
        if !placed && origin != "user-agent" {
            styles.extend(presentational.clone());
            placed = true;
        }
        let (selector, specificity) =
            specificity_of(rule, field(Some(matched), "matchingSelectors"));
        styles.push(Entry {
            style: field(Some(rule), "style").cloned().unwrap_or(Value::Null),
            origin,
            selector,
            specificity: Some(specificity),
            inline: false,
            layer: layer_of(rule, position),
            condition_active: condition_active(rule),
        });
    }
    if !placed {
        styles.extend(presentational);
    }
    if let Some(inline) = field(Some(level), "inlineStyle").filter(|i| i.is_object()) {
        styles.push(Entry {
            style: inline.clone(),
            origin: "regular".into(),
            selector: "element.style".into(),
            specificity: None,
            inline: true,
            layer: None,
            condition_active: true,
        });
    }
    styles
}

pub fn declared_properties(matched: &Value) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    let mut seen = HashSet::new();
    for entry in styles_of_level(matched, true) {
        if entry.origin == "user-agent" {
            continue;
        }
        for prop in list(field(Some(&entry.style), "cssProperties")) {
            let name = text(field(Some(prop), "name"), 256).map(|n| property_key(&n));
            if let Some(name) = name.filter(|n| !n.is_empty())
                && field(Some(prop), "implicit") != Some(&Value::Bool(true))
                && field(Some(prop), "disabled") != Some(&Value::Bool(true))
                && seen.insert(name.clone())
            {
                names.push(name);
            }
            if names.len() >= MAX_PROPERTIES {
                return names;
            }
        }
    }
    names
}

fn loser_reason(c: &Candidate) -> &'static str {
    if c.disabled {
        "disabled"
    } else if c.invalid {
        "invalid value"
    } else if !c.condition_active {
        "its @media or @supports condition doesn't apply"
    } else {
        "not applied"
    }
}

pub fn cascade_for(
    matched: &Value,
    computed: &Value,
    properties: &[String],
    headers: &HashMap<String, SheetHeader>,
) -> Value {
    let mut computed_values: HashMap<String, String> = HashMap::new();
    let entries = field(Some(computed), "computedStyle").unwrap_or(computed);
    for entry in list(Some(entries)) {
        if let (Some(name), Some(value)) = (
            text(field(Some(entry), "name"), 256).filter(|n| !n.is_empty()),
            text(field(Some(entry), "value"), 2048),
        ) {
            computed_values.insert(name, value);
        }
    }
    let own = styles_of_level(matched, true);
    let inherited: Vec<&Value> = list(field(Some(matched), "inherited"))
        .iter()
        .take(MAX_INHERITED)
        .collect();
    let registered = registered_inheritance(matched);
    let inherits = |p: &str| {
        registered
            .get(p)
            .copied()
            .unwrap_or_else(|| is_inherited(p))
    };
    let mut so_far = 0usize;
    let rows: Vec<Value> = properties
        .iter()
        .take(MAX_PROPERTIES)
        .map(|raw| {
            let property = property_key(&utf16_slice(raw, 256));
            let mut candidates = candidates_of(&own, &property, headers, 0, 0);
            let mut winner = pick_winner(&candidates);
            if winner.is_none() && inherits(&property) {
                for (i, level) in inherited.iter().enumerate() {
                    let depth = i as i64 + 1;
                    let found = candidates_of(
                        &styles_of_level(level, false),
                        &property,
                        headers,
                        depth,
                        depth * 1_000_000,
                    );
                    let offset = candidates.len();
                    let picked = pick_winner(&found);
                    candidates.extend(found);
                    if let Some(p) = picked {
                        winner = Some(offset + p);
                        break;
                    }
                }
            }
            let mut overridden: Vec<Value> = candidates
                .iter()
                .enumerate()
                .filter(|(i, _)| Some(*i) != winner)
                .map(|(_, c)| {
                    let mut row = c.declaration();
                    let reason = match winner {
                        Some(w) => reason_against(c, &candidates[w]),
                        None => loser_reason(c),
                    };
                    row.insert("reason".into(), json!(reason));
                    Value::Object(row)
                })
                .collect();
            overridden.reverse();
            let room = MAX_OVERRIDDEN_PER_PROPERTY.min(MAX_OVERRIDDEN_TOTAL.saturating_sub(so_far));
            let total = overridden.len();
            overridden.truncate(room);
            so_far += overridden.len();
            json!({
                "property": property,
                "computed": computed_values.get(&property),
                "winner": winner.map(|w| Value::Object(candidates[w].declaration())),
                "overridden": overridden,
                "overriddenOmitted": total - overridden.len().min(total),
            })
        })
        .collect();
    Value::Array(rows)
}

pub fn header_of(params: &Value) -> Option<(String, SheetHeader)> {
    let header = field(Some(params), "header");
    let id = text(field(header, "styleSheetId"), 256).filter(|i| !i.is_empty())?;
    Some((
        id,
        SheetHeader {
            url: text(field(header, "sourceURL"), 2048).filter(|u| !u.is_empty()),
            start_line: safe_whole(field(header, "startLine")).unwrap_or(0),
            start_column: safe_whole(field(header, "startColumn")).unwrap_or(0),
            is_inline: field(header, "isInline") == Some(&Value::Bool(true)),
        },
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_cascade_is_explained_like_the_old_app() {
        let fixture: Value =
            serde_json::from_str(include_str!("fixtures/cascade.json")).expect("fixture parses");
        for pair in fixture["specificity"].as_array().unwrap() {
            let selector = pair[0].as_str().unwrap();
            assert_eq!(json!(estimate_specificity(selector)), pair[1], "{selector}");
        }
        assert_eq!(
            json!(declared_properties(&fixture["matched"])),
            fixture["declared"]
        );
        let headers: HashMap<String, SheetHeader> = [
            ("s1", "https://x.test/a.css", 0, 0, false),
            ("s2", "", 10, 4, true),
            ("ua", "", 0, 0, false),
        ]
        .into_iter()
        .filter_map(|(id, url, line, column, inline)| {
            header_of(&json!({ "header": { "styleSheetId": id, "sourceURL": url, "startLine": line, "startColumn": column, "isInline": inline } }))
        })
        .collect();
        let props: Vec<String> = fixture["props"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| p.as_str().unwrap().to_owned())
            .collect();
        let got = cascade_for(&fixture["matched"], &fixture["computed"], &props, &headers);
        for (row, want) in got
            .as_array()
            .unwrap()
            .iter()
            .zip(fixture["cascade"].as_array().unwrap())
        {
            assert_eq!(row, want, "{}", want["property"]);
        }
    }
}
