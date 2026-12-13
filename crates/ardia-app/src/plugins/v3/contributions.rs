use serde::Serialize;
use serde_json::{Map, Value};

use super::manifest::{clean_text, object_list};

pub const MAX_EXTENSIONS: usize = 8;
pub const MAX_SCRIPTS: usize = 32;
pub const MAX_STYLES: usize = 32;
pub const MAX_THEMES: usize = 16;
pub const MAX_MATCHES: usize = 32;
pub const MAX_FILES: usize = 16;
pub const MAX_SITES: usize = 32;
pub use ardia_webkit::url_match::{MAX_MATCH_STARS, MAX_PATTERN_BYTES, valid_match, valid_site};
pub const MAX_PATH_BYTES: usize = 256;
pub const MAX_NAME_BYTES: usize = 40;
pub const MAX_ITEM_ID_BYTES: usize = 64;
pub const SCRIPTS_NAME: &str = "_ardia_scripts";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum RunAt {
    DocumentStart,
    DocumentEnd,
    DocumentIdle,
}

impl RunAt {
    pub fn as_str(self) -> &'static str {
        match self {
            RunAt::DocumentStart => "document_start",
            RunAt::DocumentEnd => "document_end",
            RunAt::DocumentIdle => "document_idle",
        }
    }

    pub fn parse(text: &str) -> Option<RunAt> {
        match text {
            "document_start" => Some(RunAt::DocumentStart),
            "document_end" => Some(RunAt::DocumentEnd),
            "document_idle" => Some(RunAt::DocumentIdle),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum World {
    Isolated,
    Main,
}

impl World {
    pub fn as_str(self) -> &'static str {
        match self {
            World::Isolated => "ISOLATED",
            World::Main => "MAIN",
        }
    }

    pub fn parse(text: &str) -> Option<World> {
        match text {
            "ISOLATED" => Some(World::Isolated),
            "MAIN" => Some(World::Main),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExtensionDecl {
    pub name: String,
    pub path: String,
    pub crx: bool,
    pub permissions: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScriptDecl {
    pub id: String,
    pub matches: Vec<String>,
    pub exclude_matches: Vec<String>,
    pub js: Vec<String>,
    pub run_at: RunAt,
    pub world: World,
    pub all_frames: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StyleDecl {
    pub id: String,
    pub matches: Vec<String>,
    pub exclude_matches: Vec<String>,
    pub css: Vec<String>,
    pub all_frames: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ThemeDecl {
    pub id: String,
    pub name: String,
    pub spec: String,
    pub sites: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Contributions {
    pub extensions: Vec<ExtensionDecl>,
    pub scripts: Vec<ScriptDecl>,
    pub styles: Vec<StyleDecl>,
    pub themes: Vec<ThemeDecl>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub programs: Vec<super::program_decls::ProgramDecl>,
}

impl Contributions {
    pub fn page_matches(&self) -> Vec<String> {
        let mut all: Vec<String> = self
            .scripts
            .iter()
            .flat_map(|script| script.matches.iter())
            .chain(self.styles.iter().flat_map(|style| style.matches.iter()))
            .cloned()
            .collect();
        all.sort();
        all.dedup();
        all
    }

    pub fn theme_sites(&self) -> Vec<String> {
        let mut all: Vec<String> = self
            .themes
            .iter()
            .flat_map(|theme| theme.sites.iter())
            .cloned()
            .collect();
        all.sort();
        all.dedup();
        all
    }
}

pub fn valid_relative(path: &str) -> bool {
    !path.is_empty()
        && path.len() <= MAX_PATH_BYTES
        && !path.starts_with('/')
        && path.split('/').all(|part| {
            !part.is_empty()
                && part != "."
                && part != ".."
                && !part.starts_with('~')
                && !part.contains(['\\', ':', '\0', '?', '*'])
                && !part.chars().any(char::is_control)
        })
}

pub fn valid_file(path: &str, extension: &str) -> bool {
    valid_relative(path)
        && path
            .rsplit_once('.')
            .is_some_and(|(stem, found)| !stem.is_empty() && found == extension)
}

pub fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= MAX_NAME_BYTES
        && name.starts_with(|c: char| c.is_ascii_lowercase() || c.is_ascii_digit())
        && name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_')
}

pub fn valid_item_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= MAX_ITEM_ID_BYTES
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

struct ListRule<'a> {
    key: &'a str,
    max: usize,
    required: bool,
    check: &'a dyn Fn(&str) -> bool,
    rule: &'a str,
}

const MATCHES: ListRule<'static> = ListRule {
    key: "matches",
    max: MAX_MATCHES,
    required: true,
    check: &valid_match,
    rule: MATCH_RULE,
};

const EXCLUDES: ListRule<'static> = ListRule {
    key: "excludeMatches",
    max: MAX_MATCHES,
    required: false,
    check: &valid_match,
    rule: MATCH_RULE,
};

fn valid_js(path: &str) -> bool {
    valid_file(path, "js")
}

fn valid_css(path: &str) -> bool {
    valid_file(path, "css")
}

fn string_list(
    item: &Map<String, Value>,
    at: &str,
    rule: &ListRule<'_>,
    problems: &mut Vec<String>,
) -> Vec<String> {
    let found: Option<Vec<String>> = match item.get(rule.key) {
        None if !rule.required => Some(Vec::new()),
        Some(Value::Array(items))
            if items.len() <= rule.max && (!rule.required || !items.is_empty()) =>
        {
            items
                .iter()
                .map(|item| {
                    item.as_str()
                        .filter(|text| (rule.check)(text))
                        .map(str::to_owned)
                })
                .collect()
        }
        _ => None,
    };
    found.unwrap_or_else(|| {
        problems.push(format!(
            "{at}.{} must be a list of at most {} {}",
            rule.key, rule.max, rule.rule
        ));
        Vec::new()
    })
}

fn bool_field(item: &Map<String, Value>, key: &str, at: &str, problems: &mut Vec<String>) -> bool {
    match item.get(key) {
        None => false,
        Some(Value::Bool(on)) => *on,
        Some(_) => {
            problems.push(format!("{at}.{key} must be true or false"));
            false
        }
    }
}

fn item_id(
    item: &Map<String, Value>,
    at: &str,
    fallback: String,
    problems: &mut Vec<String>,
) -> String {
    match item.get("id") {
        None => fallback,
        Some(Value::String(id)) if valid_item_id(id) => id.clone(),
        Some(_) => {
            problems.push(format!(
                "{at}.id must be 1 to {MAX_ITEM_ID_BYTES} letters, digits, dashes or underscores"
            ));
            fallback
        }
    }
}

const MATCH_RULE: &str = "http(s) match patterns like https://*.example.com/*";

fn read_extensions(
    contributes: &Map<String, Value>,
    problems: &mut Vec<String>,
) -> Vec<ExtensionDecl> {
    let mut seen = Vec::new();
    object_list(contributes, "extensions", MAX_EXTENSIONS, problems)
        .into_iter()
        .enumerate()
        .filter_map(|(index, item)| {
            let at = format!("contributes.extensions[{index}]");
            let name = item.get("name").and_then(Value::as_str).unwrap_or_default();
            let path = item.get("path").and_then(Value::as_str).unwrap_or_default();
            if !valid_name(name) || seen.contains(&name) {
                problems.push(format!(
                    "{at}.name must be a unique 1 to {MAX_NAME_BYTES} lowercase letters, digits, dashes or underscores"
                ));
                return None;
            }
            if !valid_relative(path) {
                problems.push(format!(
                    "{at}.path must be a relative folder or .crx file inside the plugin"
                ));
                return None;
            }
            seen.push(name);
            Some(ExtensionDecl {
                name: name.to_owned(),
                path: path.to_owned(),
                crx: path.ends_with(".crx"),
                permissions: Vec::new(),
            })
        })
        .collect()
}

fn unique_ids<'a>(kind: &str, ids: impl Iterator<Item = &'a str>, problems: &mut Vec<String>) {
    let mut seen = std::collections::BTreeSet::new();
    for id in ids {
        if !seen.insert(id) {
            problems.push(format!(
                "contributes.{kind} has more than one item with the id {id}"
            ));
        }
    }
}

fn read_scripts(contributes: &Map<String, Value>, problems: &mut Vec<String>) -> Vec<ScriptDecl> {
    let scripts: Vec<ScriptDecl> = object_list(contributes, "scripts", MAX_SCRIPTS, problems)
        .into_iter()
        .enumerate()
        .filter_map(|(index, item)| {
            let at = format!("contributes.scripts[{index}]");
            let before = problems.len();
            let id = item_id(item, &at, format!("script-{index}"), problems);
            let matches = string_list(item, &at, &MATCHES, problems);
            let exclude_matches = string_list(item, &at, &EXCLUDES, problems);
            let js = string_list(
                item,
                &at,
                &ListRule {
                    key: "js",
                    max: MAX_FILES,
                    required: true,
                    check: &valid_js,
                    rule: "relative .js files",
                },
                problems,
            );
            let run_at = match item.get("runAt") {
                None => Some(RunAt::DocumentIdle),
                Some(value) => value.as_str().and_then(RunAt::parse),
            };
            if run_at.is_none() {
                problems.push(format!(
                    "{at}.runAt must be document_start, document_end or document_idle"
                ));
            }
            let world = match item.get("world") {
                None => Some(World::Isolated),
                Some(value) => value.as_str().and_then(World::parse),
            };
            if world.is_none() {
                problems.push(format!("{at}.world must be ISOLATED or MAIN"));
            }
            let all_frames = bool_field(item, "allFrames", &at, problems);
            (problems.len() == before).then(|| ScriptDecl {
                id,
                matches,
                exclude_matches,
                js,
                run_at: run_at.unwrap_or(RunAt::DocumentIdle),
                world: world.unwrap_or(World::Isolated),
                all_frames,
            })
        })
        .collect();
    unique_ids(
        "scripts",
        scripts.iter().map(|script| script.id.as_str()),
        problems,
    );
    scripts
}

fn read_styles(contributes: &Map<String, Value>, problems: &mut Vec<String>) -> Vec<StyleDecl> {
    let styles: Vec<StyleDecl> = object_list(contributes, "styles", MAX_STYLES, problems)
        .into_iter()
        .enumerate()
        .filter_map(|(index, item)| {
            let at = format!("contributes.styles[{index}]");
            let before = problems.len();
            let id = item_id(item, &at, format!("style-{index}"), problems);
            let matches = string_list(item, &at, &MATCHES, problems);
            let exclude_matches = string_list(item, &at, &EXCLUDES, problems);
            let css = string_list(
                item,
                &at,
                &ListRule {
                    key: "css",
                    max: MAX_FILES,
                    required: true,
                    check: &valid_css,
                    rule: "relative .css files",
                },
                problems,
            );
            let all_frames = bool_field(item, "allFrames", &at, problems);
            (problems.len() == before).then_some(StyleDecl {
                id,
                matches,
                exclude_matches,
                css,
                all_frames,
            })
        })
        .collect();
    unique_ids(
        "styles",
        styles.iter().map(|style| style.id.as_str()),
        problems,
    );
    styles
}

fn read_themes(contributes: &Map<String, Value>, problems: &mut Vec<String>) -> Vec<ThemeDecl> {
    let mut seen: Vec<String> = Vec::new();
    object_list(contributes, "themes", MAX_THEMES, problems)
        .into_iter()
        .enumerate()
        .filter_map(|(index, item)| {
            let at = format!("contributes.themes[{index}]");
            let before = problems.len();
            let id = item.get("id").and_then(Value::as_str).unwrap_or_default();
            if !valid_item_id(id) || seen.iter().any(|known| known == id) {
                problems.push(format!("{at}.id must be a unique theme id"));
            }
            let name = item.get("name").and_then(Value::as_str).unwrap_or_default();
            if name.is_empty() || !clean_text(name, 80) {
                problems.push(format!("{at}.name must be 1 to 80 bytes"));
            }
            let sites = string_list(
                item,
                &at,
                &ListRule {
                    key: "sites",
                    max: MAX_SITES,
                    required: false,
                    check: &valid_site,
                    rule: "site hosts like example.com or *.example.com",
                },
                problems,
            );
            let mut spec = Map::new();
            for key in super::themes::OVERRIDE_KEYS {
                if let Some(value) = item.get(key) {
                    spec.insert(key.to_owned(), value.clone());
                }
            }
            let spec = Value::Object(spec);
            if let Err(found) = super::themes::parse_override(&spec) {
                problems.extend(found.into_iter().map(|problem| format!("{at}.{problem}")));
            }
            seen.push(id.to_owned());
            (problems.len() == before).then(|| ThemeDecl {
                id: id.to_owned(),
                name: name.to_owned(),
                spec: spec.to_string(),
                sites,
            })
        })
        .collect()
}

pub fn read(contributes: &Map<String, Value>, problems: &mut Vec<String>) -> Contributions {
    Contributions {
        extensions: read_extensions(contributes, problems),
        scripts: read_scripts(contributes, problems),
        styles: read_styles(contributes, problems),
        themes: read_themes(contributes, problems),
        programs: super::program_decls::read_programs(contributes, problems),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_web_match_patterns_are_accepted() {
        for good in [
            "https://example.com/*",
            "http://*.example.com/path/*",
            "*://*/*",
            "https://localhost:8080/*",
            "https://example.com:*/*",
        ] {
            assert!(valid_match(good), "{good}");
        }
        for bad in [
            "file:///*",
            "chrome://settings/*",
            "chrome-untrusted://x/*",
            "chrome-extension://abc/*",
            "devtools://devtools/*",
            "ardia://settings/*",
            "<all_urls>",
            "javascript:alert(1)",
            "https://exa*mple.com/*",
            "https://example.com",
            "https://ex ample.com/*",
            "https://example.com:99999999/*",
            "https://example.com/\"",
            "",
        ] {
            assert!(!valid_match(bad), "{bad}");
        }
        assert!(valid_match("https://*/"));
    }

    #[test]
    fn paths_names_and_sites_stay_tidy() {
        assert!(valid_relative("ext"));
        assert!(valid_relative("bundle/tool.crx"));
        for bad in ["", "/abs", "../up", "a/../b", "~/x", "a\\b", "c:x", "a/*"] {
            assert!(!valid_relative(bad), "{bad}");
        }
        assert!(valid_file("scripts/inject.js", "js"));
        assert!(!valid_file("scripts/inject.ts", "js"));
        assert!(!valid_file(".js", "js"));
        assert!(valid_name("companion"));
        assert!(!valid_name("_ardia_scripts"));
        assert!(!valid_name("Up"));
        assert!(valid_site("github.com"));
        assert!(valid_site("*.example.com"));
        assert!(!valid_site("*"));
        assert!(!valid_site("exa_mple.com"));
    }
}
