use std::collections::HashMap;
use std::sync::LazyLock;

use base64::Engine as _;
use regex::Regex;
use serde_json::{Map, Value, json};

pub const MAX_MAP_BYTES: usize = 10 * 1024 * 1024;
pub const MAX_MAPS_PER_CALL: usize = 16;
pub const MAX_SOURCE_PATH: usize = 2048;
const MAX_SEGMENTS: usize = 1_000_000;
const MAX_LINES: usize = 200_000;
const MAX_SECTIONS: usize = 64;
const B64: &str = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

type Segment = [i64; 5];

#[derive(Clone, Debug, PartialEq)]
pub struct Section {
    pub line: i64,
    pub column: i64,
    pub map: ParsedMap,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ParsedMap {
    pub sources: Vec<String>,
    pub names: Vec<String>,
    pub lines: Vec<Vec<Segment>>,
    pub sections: Option<Vec<Section>>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Original {
    pub source: String,
    pub line: i64,
    pub column: i64,
    pub name: Option<String>,
}

impl Original {
    pub fn to_json(&self) -> Value {
        json!({ "source": self.source, "line": self.line, "column": self.column, "name": self.name })
    }
}

pub fn text(value: Option<&Value>, max: usize) -> Option<String> {
    value.and_then(Value::as_str).map(|s| utf16_slice(s, max))
}

pub fn utf16_slice(text: &str, max: usize) -> String {
    let mut units = 0;
    let mut out = String::new();
    for c in text.chars() {
        units += c.len_utf16();
        if units > max {
            break;
        }
        out.push(c);
    }
    out
}

fn strings(value: Option<&Value>) -> Vec<String> {
    match value {
        Some(Value::Array(items)) => items
            .iter()
            .map(|v| v.as_str().map(|s| utf16_slice(s, 4096)).unwrap_or_default())
            .collect(),
        _ => Vec::new(),
    }
}

pub fn safe_whole(value: Option<&Value>) -> Option<i64> {
    let n = value?.as_f64()?;
    (n.fract() == 0.0 && (0.0..=9_007_199_254_740_991.0).contains(&n)).then_some(n as i64)
}

fn decode_mappings(mappings: &str) -> Option<Vec<Vec<Segment>>> {
    let chars: Vec<char> = mappings.chars().collect();
    let mut lines: Vec<Vec<Segment>> = Vec::new();
    let mut line: Vec<Segment> = Vec::new();
    let (mut source, mut src_line, mut src_col, mut name) = (0i64, 0i64, 0i64, 0i64);
    let (mut count, mut line_count) = (0usize, 0usize);
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c == ';' {
            line_count += 1;
            if line_count > MAX_LINES {
                return None;
            }
            lines.push(std::mem::take(&mut line));
            i += 1;
            continue;
        }
        if c == ',' {
            i += 1;
            continue;
        }
        let mut fields: Vec<i64> = Vec::new();
        while i < chars.len() && chars[i] != ',' && chars[i] != ';' {
            let (mut value, mut shift, mut more) = (0i64, 0u32, true);
            while more {
                let digit = chars.get(i).and_then(|c| B64.find(*c)).map(|d| d as i64);
                i += 1;
                let digit = digit.filter(|_| shift <= 30)?;
                more = digit & 32 != 0;
                value += (digit & 31) << shift;
                shift += 5;
            }
            fields.push(if value % 2 == 1 {
                -(value / 2)
            } else {
                value / 2
            });
        }
        count += 1;
        if count > MAX_SEGMENTS || !matches!(fields.len(), 1 | 4 | 5) {
            return None;
        }
        let column = line.last().map_or(0, |prev| prev[0]) + fields[0];
        if column < 0 {
            return None;
        }
        if fields.len() == 1 {
            line.push([column, -1, -1, -1, -1]);
            continue;
        }
        source += fields[1];
        src_line += fields[2];
        src_col += fields[3];
        if fields.len() == 5 {
            name += fields[4];
        }
        if source < 0 || src_line < 0 || src_col < 0 || name < 0 {
            return None;
        }
        line.push([
            column,
            source,
            src_line,
            src_col,
            if fields.len() == 5 { name } else { -1 },
        ]);
    }
    lines.push(line);
    for l in &mut lines {
        l.sort_by_key(|segment| segment[0]);
    }
    Some(lines)
}

static XSSI: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\)\]\}'[^\n]*\n").expect("xssi"));
static SCHEME: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^[a-z]+:").expect("scheme"));

fn safe_json(raw: &str) -> Option<Value> {
    if raw.encode_utf16().count() > MAX_MAP_BYTES {
        return None;
    }
    serde_json::from_str(&XSSI.replace(raw, "")).ok()
}

pub fn parse_source_map(raw: &Value, depth: usize) -> Option<ParsedMap> {
    let parsed;
    let value = match raw {
        Value::String(text) => {
            parsed = safe_json(text)?;
            &parsed
        }
        other => other,
    };
    let fields = value.as_object()?;
    if fields.get("version").and_then(Value::as_f64) != Some(3.0) {
        return None;
    }
    if let Some(Value::Array(sections)) = fields.get("sections") {
        if depth > 0 || sections.len() > MAX_SECTIONS {
            return None;
        }
        let mut out = Vec::new();
        for section in sections {
            let section = section.as_object()?;
            let offset = section.get("offset").and_then(Value::as_object)?;
            let map = parse_source_map(section.get("map").unwrap_or(&Value::Null), depth + 1)?;
            let line = safe_whole(offset.get("line"))?;
            let column = safe_whole(offset.get("column"))?;
            out.push(Section { line, column, map });
        }
        return Some(ParsedMap {
            sources: Vec::new(),
            names: Vec::new(),
            lines: Vec::new(),
            sections: Some(out),
        });
    }
    let mappings = fields.get("mappings").and_then(Value::as_str)?;
    let root = match fields.get("sourceRoot").and_then(Value::as_str) {
        Some(root) if !root.is_empty() && root.encode_utf16().count() <= MAX_SOURCE_PATH => {
            if root.ends_with('/') {
                root.to_owned()
            } else {
                format!("{root}/")
            }
        }
        _ => String::new(),
    };
    let sources = strings(fields.get("sources"))
        .into_iter()
        .map(|s| {
            let joined = if !root.is_empty() && !SCHEME.is_match(&s) {
                format!("{root}{s}")
            } else {
                s
            };
            utf16_slice(&joined, MAX_SOURCE_PATH)
        })
        .collect();
    Some(ParsedMap {
        sources,
        names: strings(fields.get("names")),
        lines: decode_mappings(mappings)?,
        sections: None,
    })
}

pub fn original_position_for(map: &ParsedMap, line0: i64, column0: i64) -> Option<Original> {
    if let Some(sections) = &map.sections {
        let chosen = sections
            .iter()
            .rev()
            .find(|s| s.line < line0 || (s.line == line0 && s.column <= column0))?;
        let column = if line0 == chosen.line {
            column0 - chosen.column
        } else {
            column0
        };
        return original_position_for(&chosen.map, line0 - chosen.line, column);
    }
    let segments = usize::try_from(line0).ok().and_then(|l| map.lines.get(l))?;
    let found = segments.partition_point(|segment| segment[0] <= column0);
    let segment = segments.get(found.checked_sub(1)?)?;
    if segment[1] < 0 {
        return None;
    }
    let source = map.sources.get(segment[1] as usize)?.clone();
    Some(Original {
        source,
        line: segment[2] + 1,
        column: segment[3] + 1,
        name: (segment[4] >= 0)
            .then(|| map.names.get(segment[4] as usize).cloned())
            .flatten(),
    })
}

fn source_matches(source: &str, wanted: &str) -> bool {
    let trimmed = wanted
        .strip_prefix("./")
        .or_else(|| wanted.strip_prefix('/'))
        .unwrap_or(wanted);
    source == wanted || source.ends_with(&format!("/{trimmed}"))
}

pub fn generated_position_for(
    map: &ParsedMap,
    wanted: &str,
    line1: i64,
    column1: Option<i64>,
) -> Option<(i64, i64)> {
    if let Some(sections) = &map.sections {
        for section in sections {
            if let Some((line, column)) =
                generated_position_for(&section.map, wanted, line1, column1)
            {
                let column = if line == 0 {
                    column + section.column
                } else {
                    column
                };
                return Some((line + section.line, column));
            }
        }
        return None;
    }
    let indexes: Vec<i64> = map
        .sources
        .iter()
        .enumerate()
        .filter(|(_, s)| source_matches(s, wanted))
        .map(|(i, _)| i as i64)
        .collect();
    if indexes.is_empty() {
        return None;
    }
    let mut best: Option<(i64, i64, i64)> = None;
    for (gen_line, segments) in map.lines.iter().enumerate() {
        let gen_line = gen_line as i64;
        for segment in segments {
            if !indexes.contains(&segment[1]) || segment[2] != line1 - 1 {
                continue;
            }
            if column1.is_some_and(|c| segment[3] < c - 1) {
                continue;
            }
            let better = match best {
                None => true,
                Some((line, column, src_col)) => {
                    segment[3] < src_col
                        || (segment[3] == src_col
                            && (gen_line < line || (gen_line == line && segment[0] < column)))
                }
            };
            if better {
                best = Some((gen_line, segment[0], segment[3]));
            }
        }
    }
    best.map(|(line, column, _)| (line, column))
}

const MARKER: &str = "sourceMappingURL=";
static DIRECTIVE_LEAD: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?://|/\*)[ \t]{0,16}[#@][ \t]{0,16}$").expect("lead"));
static MAP_REF: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"^[^\s'"`]+$"#).expect("ref"));
static COMMENT_ONLY: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\s*(?://|/\*|\*)").expect("comment"));

fn directive_of(line: &str) -> Option<String> {
    let trimmed = line.trim_end();
    let at = trimmed.rfind(MARKER)?;
    let before: String = {
        let head = &trimmed[..at];
        let chars: Vec<char> = head.chars().collect();
        chars[chars.len().saturating_sub(40)..].iter().collect()
    };
    if !DIRECTIVE_LEAD.is_match(&before) {
        return None;
    }
    let mut found = &trimmed[at + MARKER.len()..];
    if let Some(stripped) = found.strip_suffix("*/") {
        found = stripped.trim_end();
    }
    (!found.is_empty() && MAP_REF.is_match(found)).then(|| found.to_owned())
}

pub fn source_map_ref_of(script: &str) -> Option<String> {
    for line in script.rsplit('\n') {
        if line.trim().is_empty() {
            continue;
        }
        if let Some(found) = directive_of(line) {
            return Some(found);
        }
        if !COMMENT_ONLY.is_match(line) || line.contains('`') {
            return None;
        }
    }
    None
}

pub fn is_data_url(value: &str) -> bool {
    value.len() >= 5 && value[..5].eq_ignore_ascii_case("data:")
}

static INLINE_MAP: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^data:application/json(?:;charset=[A-Za-z0-9_-]+)?;base64,([A-Za-z0-9+/=]+)$")
        .expect("inline")
});

pub fn inline_map_text(found: &str) -> Option<String> {
    let data = INLINE_MAP.captures(found)?.get(1)?.as_str();
    if data.len() > MAX_MAP_BYTES * 4 / 3 {
        return None;
    }
    let trimmed = data.trim_end_matches('=');
    let bytes = base64::engine::general_purpose::STANDARD_NO_PAD
        .decode(trimmed)
        .ok()?;
    String::from_utf8(bytes).ok()
}

#[derive(Default)]
pub struct Resolver {
    maps: HashMap<String, Option<ParsedMap>>,
    order: Vec<String>,
    scripts: HashMap<String, String>,
    loads: usize,
    pub failures: Vec<(String, &'static str)>,
}

impl Resolver {
    pub fn new(maps: Option<&Map<String, Value>>, scripts: Option<&Map<String, Value>>) -> Self {
        let mut out = Self::default();
        for (url, raw) in maps.into_iter().flatten().take(MAX_MAPS_PER_CALL) {
            let parsed = match raw {
                Value::String(text) if is_data_url(text) => {
                    inline_map_text(text).and_then(|text| parse_source_map(&Value::String(text), 0))
                }
                other => parse_source_map(other, 0),
            };
            if parsed.is_none() {
                out.failures.push((utf16_slice(url, 2048), "bad-map"));
            }
            out.set(url, parsed);
        }
        for (url, raw) in scripts.into_iter().flatten().take(MAX_MAPS_PER_CALL) {
            if let Some(text) = raw.as_str() {
                out.scripts.insert(url.clone(), text.to_owned());
            }
        }
        out
    }

    fn set(&mut self, url: &str, map: Option<ParsedMap>) {
        if !self.maps.contains_key(url) {
            self.order.push(url.to_owned());
        }
        self.maps.insert(url.to_owned(), map);
    }

    pub fn resolved_count(&self) -> usize {
        self.maps.values().filter(|m| m.is_some()).count()
    }

    fn fail(&mut self, url: &str, reason: &'static str) -> Option<ParsedMap> {
        let shown = utf16_slice(url, 2048);
        if !self.failures.iter().any(|(u, _)| *u == shown) {
            self.failures.push((shown, reason));
        }
        self.set(url, None);
        None
    }

    pub fn map_for(&mut self, script_url: &str, map_ref: Option<&str>) -> Option<ParsedMap> {
        if let Some(known) = self.maps.get(script_url) {
            return known.clone();
        }
        let found = match map_ref {
            Some(r) => Some(r.to_owned()),
            None => self
                .scripts
                .get(script_url)
                .and_then(|script| source_map_ref_of(script)),
        };
        let Some(found) = found.filter(|r| !r.is_empty()) else {
            return self.fail(script_url, "no-map");
        };
        if !is_data_url(&found) {
            return self.fail(script_url, "not-inline");
        }
        self.loads += 1;
        if self.loads > MAX_MAPS_PER_CALL {
            return self.fail(script_url, "limit");
        }
        let Some(parsed) =
            inline_map_text(&found).and_then(|text| parse_source_map(&Value::String(text), 0))
        else {
            return self.fail(script_url, "bad-map");
        };
        self.set(script_url, Some(parsed.clone()));
        Some(parsed)
    }

    pub fn failures_json(&self) -> Value {
        Value::Array(
            self.failures
                .iter()
                .map(|(url, reason)| json!({ "url": url, "reason": reason }))
                .collect(),
        )
    }
}
