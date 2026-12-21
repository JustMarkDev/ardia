pub mod air_traffic;
pub mod bookmarks;
pub mod cascade;
pub mod challenge;
pub mod debug;
pub mod dev;
pub mod devtools;
pub mod devtools_inspect;
pub mod downloads;
pub mod extensions;
pub mod favicons;
pub mod features;
pub mod files;
pub mod focus;
pub mod handoff;
pub mod history;
pub mod interceptors;
pub mod issues;
pub mod kit;
pub mod live;
pub mod logpoints;
pub mod media;
pub mod menus;
pub mod offscreen;
pub mod page_window_drag;
pub mod peek;
pub mod perf;
pub mod pins;
pub mod presets;
pub mod profiles;
pub mod prompts;
pub mod redact;
pub mod remote;
pub mod schema;
pub mod secrets;
pub mod settings;
pub mod shared_folders;
pub mod sites;
pub mod source_maps;
pub mod spaces;
pub mod splits;
pub mod stacks;
pub mod sync;
pub mod tab_engine;
pub mod tab_engine_act;
pub mod tab_fork;
pub mod table;
pub mod targets;
pub mod trace;
pub mod windows;

use serde_json::{Map, Value, json};

pub const MAX_OPS: usize = 500;
const MAX_URLS: usize = 100;
const MAX_ID: usize = 128;
const MAX_TEXT: usize = 200;
const MAX_URL: usize = 8192;
const MAX_SYMBOL: usize = 64;
const MAX_EMOJI: usize = 16;

pub const NO_GROUP_ICON: &str = "symbol:square.stack.fill";
pub const NO_ROW_ICON: &str = "symbol:ardia:no-icon";
pub const TINTS: [&str; 9] = [
    "grey", "blue", "red", "yellow", "green", "pink", "purple", "cyan", "orange",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Ref,
    Refs,
    Group,
    GroupOrNull,
    Id,
    Profile,
    Urls,
    Bool,
    Text,
    TextOrNull,
    Icon,
    Color,
    PinAs,
}

struct OpSpec {
    name: &'static str,
    required: &'static [&'static str],
    fields: &'static [(&'static str, Kind)],
}

const SPECS: &[OpSpec] = &[
    OpSpec {
        name: "open",
        required: &["urls"],
        fields: &[
            ("urls", Kind::Urls),
            ("window", Kind::Id),
            ("profile", Kind::Profile),
            ("group", Kind::Group),
            ("before", Kind::Ref),
            ("after", Kind::Ref),
            ("pin", Kind::PinAs),
            ("activate", Kind::Bool),
            ("container", Kind::Text),
        ],
    },
    OpSpec {
        name: "tab.move",
        required: &["tabs"],
        fields: &[
            ("tabs", Kind::Refs),
            ("group", Kind::GroupOrNull),
            ("before", Kind::Ref),
            ("after", Kind::Ref),
            ("window", Kind::Id),
            ("profile", Kind::Profile),
        ],
    },
    OpSpec {
        name: "tab.pin",
        required: &["tabs"],
        fields: &[("tabs", Kind::Refs), ("as", Kind::PinAs)],
    },
    OpSpec {
        name: "tab.unpin",
        required: &["tabs"],
        fields: &[("tabs", Kind::Refs)],
    },
    OpSpec {
        name: "tab.activate",
        required: &["tab"],
        fields: &[("tab", Kind::Ref)],
    },
    OpSpec {
        name: "tab.mute",
        required: &["tabs"],
        fields: &[("tabs", Kind::Refs)],
    },
    OpSpec {
        name: "tab.unmute",
        required: &["tabs"],
        fields: &[("tabs", Kind::Refs)],
    },
    OpSpec {
        name: "tab.sleep",
        required: &["tabs"],
        fields: &[("tabs", Kind::Refs)],
    },
    OpSpec {
        name: "tab.wake",
        required: &["tabs"],
        fields: &[("tabs", Kind::Refs)],
    },
    OpSpec {
        name: "tab.close",
        required: &["tabs"],
        fields: &[("tabs", Kind::Refs)],
    },
    OpSpec {
        name: "tab.rename",
        required: &["tab", "title"],
        fields: &[("tab", Kind::Ref), ("title", Kind::TextOrNull)],
    },
    OpSpec {
        name: "tab.icon",
        required: &["tab", "icon"],
        fields: &[("tab", Kind::Ref), ("icon", Kind::Icon)],
    },
    OpSpec {
        name: "group.create",
        required: &[],
        fields: &[
            ("tabs", Kind::Refs),
            ("urls", Kind::Urls),
            ("window", Kind::Id),
            ("profile", Kind::Profile),
            ("parent", Kind::Group),
            ("pinned", Kind::Bool),
            ("name", Kind::Text),
            ("icon", Kind::Icon),
            ("color", Kind::Color),
            ("collapsed", Kind::Bool),
            ("before", Kind::Ref),
            ("after", Kind::Ref),
        ],
    },
    OpSpec {
        name: "group.update",
        required: &["group"],
        fields: &[
            ("group", Kind::Group),
            ("name", Kind::Text),
            ("icon", Kind::Icon),
            ("color", Kind::Color),
            ("collapsed", Kind::Bool),
        ],
    },
    OpSpec {
        name: "group.move",
        required: &["group"],
        fields: &[
            ("group", Kind::Group),
            ("parent", Kind::GroupOrNull),
            ("pinned", Kind::Bool),
            ("before", Kind::Ref),
            ("after", Kind::Ref),
            ("window", Kind::Id),
            ("profile", Kind::Profile),
        ],
    },
    OpSpec {
        name: "group.ungroup",
        required: &["group"],
        fields: &[("group", Kind::Group)],
    },
    OpSpec {
        name: "group.close",
        required: &["group"],
        fields: &[("group", Kind::Group)],
    },
    OpSpec {
        name: "group.delete",
        required: &["group"],
        fields: &[("group", Kind::Group)],
    },
];

#[derive(Clone, Debug, PartialEq)]
pub struct Op {
    pub name: &'static str,
    pub fields: Map<String, Value>,
}

impl Op {
    pub fn get(&self, key: &str) -> Option<&Value> {
        self.fields.get(key)
    }

    pub fn has(&self, key: &str) -> bool {
        self.fields.contains_key(key)
    }

    pub fn text(&self, key: &str) -> Option<&str> {
        self.fields.get(key).and_then(Value::as_str)
    }

    pub fn flag(&self, key: &str) -> Option<bool> {
        self.fields.get(key).and_then(Value::as_bool)
    }

    pub fn list(&self, key: &str) -> Vec<String> {
        self.fields
            .get(key)
            .and_then(Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .filter_map(Value::as_str)
                    .map(str::to_owned)
                    .collect()
            })
            .unwrap_or_default()
    }

    pub fn anchor(&self) -> Option<&str> {
        self.text("before").or_else(|| self.text("after"))
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct ParseError {
    pub index: i64,
    pub code: &'static str,
    pub message: String,
}

pub fn utf16_len(text: &str) -> usize {
    text.encode_utf16().count()
}

fn ref_index(text: &str) -> Option<usize> {
    let digits = text.strip_prefix('$')?;
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    Some(digits.parse::<usize>().unwrap_or(usize::MAX))
}

pub fn result_ref(text: &str) -> Option<usize> {
    ref_index(text)
}

fn is_ref(value: &Value, index: usize) -> bool {
    let Some(text) = value.as_str() else {
        return false;
    };
    let length = utf16_len(text);
    if length == 0 || length > MAX_ID {
        return false;
    }
    if !text.starts_with('$') {
        return true;
    }
    ref_index(text).is_some_and(|at| at < index)
}

fn has_control(text: &str, wide: bool) -> bool {
    text.chars().any(|c| {
        let code = c as u32;
        code <= 0x1f || code == 0x7f || (wide && (0x80..=0x9f).contains(&code))
    })
}

fn is_name(text: &str) -> bool {
    !text.trim().is_empty() && utf16_len(text) <= MAX_TEXT && !has_control(text, true)
}

fn group_field(value: &Value, index: usize) -> Option<Value> {
    match value {
        Value::String(text) if ref_index(text).is_some() => {
            is_ref(value, index).then(|| value.clone())
        }
        Value::String(text) => is_name(text).then(|| value.clone()),
        Value::Object(fields) => {
            if fields.len() != 1 {
                return None;
            }
            let name = fields.get("name")?.as_str()?;
            is_name(name).then(|| json!({ "name": name.trim() }))
        }
        _ => None,
    }
}

const GROUP_FIELD: &str =
    "a group id, a group's name, {\"name\": \"…\"}, or $N for an earlier operation's group";

fn known_emoji(text: &str) -> bool {
    let bare: String = text.chars().filter(|c| *c != '\u{fe0f}').collect();
    ardia_ui::icon_picker::emoji::emoji_sections()
        .iter()
        .flat_map(|section| section.emoji.iter())
        .any(|entry| {
            entry
                .emoji
                .chars()
                .filter(|c| *c != '\u{fe0f}')
                .eq(bare.chars())
        })
}

fn symbol_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= MAX_SYMBOL
        && name.split('.').all(|part| {
            !part.is_empty()
                && part
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
        })
}

pub fn icon_value(value: &Value) -> Option<Value> {
    match value {
        Value::Null => Some(Value::Null),
        Value::String(text) if text == "none" => Some(Value::String(NO_GROUP_ICON.into())),
        Value::String(text) => {
            if let Some(name) = text.strip_prefix("symbol:")
                && symbol_name(name)
            {
                return Some(Value::String(format!("symbol:{name}")));
            }
            (utf16_len(text) <= MAX_EMOJI && known_emoji(text)).then(|| value.clone())
        }
        _ => None,
    }
}

fn shown_value(value: &str) -> String {
    let units: Vec<u16> = value.encode_utf16().take(200).collect();
    serde_json::to_string(&String::from_utf16_lossy(&units)).unwrap_or_default()
}

fn internal_page(url: &str) -> bool {
    matches!(
        ardia_ui::pages::InternalPage::of(url),
        Some(
            ardia_ui::pages::InternalPage::History { .. }
                | ardia_ui::pages::InternalPage::Bookmarks { .. }
                | ardia_ui::pages::InternalPage::Downloads
                | ardia_ui::pages::InternalPage::Plugin { key: Some(_) }
        )
    )
}

pub fn openable_url(value: &str) -> Result<String, String> {
    if value.trim().is_empty() {
        return Err("An empty URL.".into());
    }
    if utf16_len(value) > MAX_URL {
        return Err("A URL longer than 8192 characters.".into());
    }
    let Some(url) = ardia_state::omnibox::url::fixup_url(value) else {
        return Err(format!("{} isn't a URL Ardia opens.", shown_value(value)));
    };
    if url == "about:blank" || internal_page(&url) {
        return Ok(url);
    }
    if ardia_state::tabs::is_new_tab_address(&url) {
        return Ok(String::new());
    }
    match crate::control_decide::url_parts(&url) {
        Some(parts) if parts.scheme == "http" || parts.scheme == "https" => Ok(url),
        Some(parts) if parts.scheme == "file" && parts.authority => Ok(url),
        _ => Err(format!(
            "{}: the ardia command opens http, https and file URLs, about:blank and ardia://history, bookmarks, downloads, plugin pages and newtab.",
            shown_value(value)
        )),
    }
}

enum Checked {
    Good(Value),
    Bad(String),
    Refused(String),
}

fn check(kind: Kind, value: &Value, index: usize) -> Checked {
    let bad = |text: &str| Checked::Bad(text.to_owned());
    match kind {
        Kind::Group => group_field(value, index).map_or_else(|| bad(GROUP_FIELD), Checked::Good),
        Kind::GroupOrNull if value.is_null() => Checked::Good(Value::Null),
        Kind::GroupOrNull => group_field(value, index)
            .map_or_else(|| Checked::Bad(format!("{GROUP_FIELD}, or null")), Checked::Good),
        Kind::Ref if is_ref(value, index) => Checked::Good(value.clone()),
        Kind::Ref => bad("an id (or $N for an earlier operation's result)"),
        Kind::Refs => match value.as_array() {
            Some(items)
                if !items.is_empty()
                    && items.len() <= MAX_OPS
                    && items.iter().all(|item| is_ref(item, index)) =>
            {
                Checked::Good(value.clone())
            }
            _ => bad("a non-empty list of ids"),
        },
        Kind::Profile if profiles::is_name(Some(value)) => Checked::Good(value.clone()),
        Kind::Profile => bad("a profile ID or name"),
        Kind::Id => match value.as_str() {
            Some(text) if !text.is_empty() && utf16_len(text) <= MAX_ID => {
                Checked::Good(value.clone())
            }
            _ => bad("an id"),
        },
        Kind::Bool if value.is_boolean() => Checked::Good(value.clone()),
        Kind::Bool => bad("true or false"),
        Kind::Text => match value.as_str() {
            Some(text) if utf16_len(text) <= MAX_TEXT && !has_control(text, false) => {
                Checked::Good(Value::String(text.trim().to_owned()))
            }
            _ => Checked::Bad(format!(
                "text of at most {MAX_TEXT} characters without control characters"
            )),
        },
        Kind::TextOrNull if value.is_null() => Checked::Good(Value::Null),
        Kind::TextOrNull => check(Kind::Text, value, index),
        Kind::PinAs => match value.as_str() {
            Some("tile" | "row") => Checked::Good(value.clone()),
            _ => bad("\"tile\" or \"row\""),
        },
        Kind::Color => match value.as_str() {
            Some(text) if text == "neutral" || text == "none" || TINTS.contains(&text) => {
                Checked::Good(value.clone())
            }
            _ => Checked::Bad(format!("one of neutral, none, {}", TINTS.join(", "))),
        },
        Kind::Icon => icon_value(value).map_or_else(
            || bad("an emoji from Ardia's picker, symbol:<SF Symbol name>, \"none\", or null to reset"),
            Checked::Good,
        ),
        Kind::Urls => {
            let single;
            let list = match value {
                Value::String(_) => {
                    single = vec![value.clone()];
                    &single
                }
                Value::Array(items) => items,
                _ => return Checked::Bad(format!("a URL or a list of 1 to {MAX_URLS} URLs")),
            };
            if list.is_empty() || list.len() > MAX_URLS || !list.iter().all(Value::is_string) {
                return Checked::Bad(format!("a URL or a list of 1 to {MAX_URLS} URLs"));
            }
            let mut urls = Vec::with_capacity(list.len());
            for raw in list.iter().filter_map(Value::as_str) {
                match openable_url(raw) {
                    Ok(url) => urls.push(Value::String(url)),
                    Err(problem) => return Checked::Refused(problem),
                }
            }
            Checked::Good(Value::Array(urls))
        }
    }
}

pub fn op_names() -> String {
    SPECS.iter().map(|s| s.name).collect::<Vec<_>>().join(", ")
}

pub fn parse_ops(value: Option<&Value>) -> Result<Vec<Op>, ParseError> {
    let list = value
        .and_then(Value::as_array)
        .filter(|l| !l.is_empty() && l.len() <= MAX_OPS)
        .ok_or_else(|| ParseError {
            index: -1,
            code: "bad_request",
            message: format!("ops is a list of 1 to {MAX_OPS} operations."),
        })?;
    let mut out = Vec::with_capacity(list.len());
    for (index, raw) in list.iter().enumerate() {
        let fail = |message: String, code: &'static str| ParseError {
            index: index as i64,
            code,
            message: format!("Operation {index}: {message}"),
        };
        let Some(fields) = raw.as_object() else {
            return Err(fail("an operation is a JSON object.".into(), "bad_request"));
        };
        let Some(spec) = fields
            .get("op")
            .and_then(Value::as_str)
            .and_then(|name| SPECS.iter().find(|s| s.name == name))
        else {
            return Err(fail(
                format!("op is one of: {}.", op_names()),
                "bad_request",
            ));
        };
        let mut op = Op {
            name: spec.name,
            fields: Map::new(),
        };
        for (key, given) in fields {
            if key == "op" {
                continue;
            }
            let Some((_, kind)) = spec.fields.iter().find(|(name, _)| name == key) else {
                let takes: Vec<&str> = spec.fields.iter().map(|(name, _)| *name).collect();
                return Err(fail(
                    format!(
                        "{} takes no {key} (it takes {}).",
                        spec.name,
                        takes.join(", ")
                    ),
                    "bad_request",
                ));
            };
            match check(*kind, given, index) {
                Checked::Good(value) => {
                    op.fields.insert(key.clone(), value);
                }
                Checked::Bad(text) => {
                    return Err(fail(format!("{key} must be {text}."), "bad_request"));
                }
                Checked::Refused(text) => return Err(fail(text, "refused")),
            }
        }
        let missing: Vec<&str> = spec
            .required
            .iter()
            .filter(|key| !op.has(key))
            .copied()
            .collect();
        if !missing.is_empty() {
            return Err(fail(
                format!("{} needs {}.", spec.name, missing.join(" and ")),
                "bad_request",
            ));
        }
        if op.has("before") && op.has("after") {
            return Err(fail(
                "give before or after, not both.".into(),
                "bad_request",
            ));
        }
        if spec.name == "group.update" && op.fields.len() < 2 {
            return Err(fail(
                "group.update needs name, icon, color or collapsed.".into(),
                "bad_request",
            ));
        }
        if spec.name == "tab.move"
            && !["window", "profile", "group", "before", "after"]
                .iter()
                .any(|key| op.has(key))
        {
            return Err(fail(
                "tab.move needs a destination: group, before, after, window or profile.".into(),
                "bad_request",
            ));
        }
        out.push(op);
    }
    Ok(out)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    fn refused(ops: Value) -> ParseError {
        parse_ops(Some(&ops)).expect_err("refused")
    }

    #[test]
    fn control_profile_name_accepts_the_full_profile_limit_without_extending_window_ids() {
        let name = "😃".repeat(100);
        let ops = json!([{"op": "open", "urls": ["about:blank"], "profile": name}]);
        let parsed = parse_ops(Some(&ops)).expect("200 UTF-16 units");
        assert_eq!(parsed[0].text("profile"), Some(name.as_str()));
        let too_long = format!("{name}x");
        assert_eq!(
            refused(json!([{"op":"open","urls":["about:blank"],"profile":too_long}])).code,
            "bad_request"
        );
        assert_eq!(
            refused(json!([{"op":"open","urls":["about:blank"],"window":name}])).code,
            "bad_request"
        );
    }

    #[test]
    fn ops_are_checked_like_the_old_app() {
        assert_eq!(
            refused(json!([])).message,
            "ops is a list of 1 to 500 operations."
        );
        assert_eq!(refused(json!("x")).index, -1);
        assert_eq!(
            refused(json!([1])).message,
            "Operation 0: an operation is a JSON object."
        );
        assert!(
            refused(json!([{"op": "fly"}]))
                .message
                .starts_with("Operation 0: op is one of: open, tab.move")
        );
        assert_eq!(
            refused(json!([{"op": "tab.pin", "tabs": ["a"], "x": 1}])).message,
            "Operation 0: tab.pin takes no x (it takes tabs, as)."
        );
        assert_eq!(
            refused(json!([{"op": "tab.close"}])).message,
            "Operation 0: tab.close needs tabs."
        );
        assert_eq!(
            refused(json!([{"op": "tab.rename", "tab": "a"}])).message,
            "Operation 0: tab.rename needs title."
        );
        assert_eq!(
            refused(json!([{"op": "tab.close", "tabs": ["$0"]}])).message,
            "Operation 0: tabs must be a non-empty list of ids."
        );
        assert_eq!(
            refused(json!([{"op": "tab.move", "tabs": ["a"]}])).message,
            "Operation 0: tab.move needs a destination: group, before, after, window or profile."
        );
        assert_eq!(
            refused(json!([{"op": "tab.move", "tabs": ["a"], "before": "b", "after": "c"}]))
                .message,
            "Operation 0: give before or after, not both."
        );
        assert_eq!(
            refused(json!([{"op": "group.update", "group": "g"}])).message,
            "Operation 0: group.update needs name, icon, color or collapsed."
        );
        let js = refused(json!([{"op": "open", "urls": "javascript:alert(1)"}]));
        assert_eq!(js.code, "refused");
        let ftp = refused(json!([{"op": "open", "urls": ["ftp://x.test/a"]}]));
        assert_eq!(ftp.code, "refused");
        assert!(ftp.message.contains("the ardia command opens http"));
        assert_eq!(
            refused(json!([{"op": "group.update", "group": "g", "color": "teal"}])).message,
            "Operation 0: color must be one of neutral, none, grey, blue, red, yellow, green, pink, purple, cyan, orange."
        );
        assert_eq!(
            refused(json!([{"op": "tab.rename", "tab": "a", "title": "a\u{7}b"}])).code,
            "bad_request"
        );
        let ok = parse_ops(Some(&json!([
            {"op": "open", "urls": "example.com"},
            {"op": "group.create", "tabs": ["$0"], "name": "  Work  ", "icon": "none", "color": "neutral"},
            {"op": "tab.icon", "tab": "$0", "icon": "symbol:star.fill"},
            {"op": "tab.move", "tabs": ["$0"], "group": {"name": " Work "}}
        ])))
        .expect("ok");
        assert_eq!(ok[0].fields["urls"], json!(["https://example.com"]));
        assert_eq!(ok[1].fields["name"], json!("Work"));
        assert_eq!(ok[1].fields["icon"], json!(NO_GROUP_ICON));
        assert_eq!(ok[2].fields["icon"], json!("symbol:star.fill"));
        assert_eq!(ok[3].fields["group"], json!({"name": "Work"}));
    }

    #[test]
    fn urls_open_only_what_the_old_app_opens() {
        let page = "ardia://plugin/reading/progress";
        assert_eq!(openable_url(page), Ok(page.into()));
        assert!(openable_url("ardia://plugin/reading").is_err());
        assert_eq!(openable_url(" "), Err("An empty URL.".into()));
        assert_eq!(openable_url("about:blank"), Ok("about:blank".into()));
        assert_eq!(openable_url("ardia://newtab"), Ok(String::new()));
        assert_eq!(
            openable_url("ardia://history"),
            Ok("ardia://history".into())
        );
        assert_eq!(
            openable_url("file:///tmp/a.html"),
            Ok("file:///tmp/a.html".into())
        );
        assert!(openable_url("data:text/html,hi").is_err());
        assert!(openable_url(&"a".repeat(9000)).is_err());
        for refused in [
            "https://user:secret@example.com/",
            "http://example.com:0/",
            "http://example.com:99999/",
            "file:/tmp/a.html",
        ] {
            assert!(openable_url(refused).is_err(), "{refused}");
        }
        assert_eq!(
            openable_url("https://example.com:8443/a?b#c"),
            Ok("https://example.com:8443/a?b#c".into())
        );
    }

    #[test]
    fn hostile_inputs_never_panic_the_op_parser() {
        let hostile = [
            json!(null),
            json!({}),
            json!([null]),
            json!([{"op": null}]),
            json!([{"op": "open", "urls": [null]}]),
            json!([{"op": "open", "urls": "\u{0000}"}]),
            json!([{"op": "tab.close", "tabs": [{"__proto__": 1}]}]),
            json!([{"op": "group.create", "name": "\u{202e}x", "icon": "😀\u{200d}"}]),
            json!([{"op": "tab.icon", "tab": "a", "icon": "symbol:../../x"}]),
            json!([{"op": "group.move", "group": {"name": "x", "y": 1}}]),
            json!([{"op": "open", "urls": "https://a.test/", "window": "x".repeat(200)}]),
        ];
        for doc in hostile {
            assert!(parse_ops(Some(&doc)).is_err(), "{doc}");
        }
        let many: Vec<Value> = (0..501)
            .map(|_| json!({"op": "tab.close", "tabs": ["a"]}))
            .collect();
        assert!(parse_ops(Some(&Value::Array(many))).is_err());
    }

    pub(crate) fn shared_hostile_values() -> Vec<Value> {
        let breaks = [
            "\n", "\r", "\r\n", "\u{c}", "\u{b}", "\u{85}", "\u{2028}", "\u{2029}",
        ];
        let controls = [
            "\u{0}", "\t", "\u{1f}", "\u{7f}", "\u{feff}", "\u{200b}", "\u{202e}", "\u{ad}",
        ];
        let urls = [
            "javascript:void(0)",
            "JaVaScRiPt:void(0)",
            " javascript:void(0)",
            "java\tscript:void(0)",
            "java\nscript:void(0)",
            "javascript%3Avoid(0)",
            "vbscript:msgbox(1)",
            "data:text/html,<p>ardia fixture</p>",
            "data:text/html;base64,PHA+YXJkaWEgZml4dHVyZTwvcD4=",
            "chrome://settings",
            "chrome://settings/cookies",
            "ardia://settings/cookies",
            "ardia://flags",
            "chrome://extensions/shortcuts",
            "chrome-untrusted://ardia-fixture",
            "chrome-extension://abcdefghijklmnopabcdefghijklmnop/page.html",
            "devtools://devtools/bundled/inspector.html",
            "view-source:https://ardia-fixture.invalid/",
            "blob:https://ardia-fixture.invalid/00000000-0000-0000-0000-000000000000",
            "filesystem:https://ardia-fixture.invalid/temporary/x",
            "about:srcdoc",
            "ardia://ardia-fixture-unknown",
            "arc://ardia-fixture-unknown",
        ];
        let paths = [
            "../../etc/hosts",
            "..%2f..%2fetc%2fhosts",
            "%252e%252e%252fetc",
            "..\\..\\etc\\hosts",
            "/etc/hosts",
            "~/.ssh/id_ed25519",
            "a.json\u{0}.png",
        ];
        let keys = [
            "__proto__",
            "constructor",
            "prototype",
            "toString",
            "hasOwnProperty",
            "valueOf",
            "length",
            "__defineGetter__",
        ];
        let mut out: Vec<Value> = Vec::new();
        for text in breaks
            .iter()
            .chain(&controls)
            .chain(&urls)
            .chain(&paths)
            .chain(&keys)
        {
            out.push(json!(text));
            out.push(json!(format!("x{text}y")));
        }
        for br in breaks {
            out.push(json!(format!(
                "https://ardia-fixture.invalid/{br}javascript:void(0)"
            )));
        }
        out.push(json!("a".repeat(10_000)));
        out.push(json!("a".repeat(1_000_000)));
        out.extend([
            Value::Null,
            json!(0),
            json!(-1),
            json!(0.5),
            json!(9_007_199_254_740_993_u64),
            json!(true),
            json!(false),
            json!(""),
            json!([]),
            json!({}),
            json!([""]),
            json!([[[]]]),
            json!({"__proto__": {"ardiaPolluted": true}}),
            json!({"toString": "https://ardia-fixture.invalid/"}),
            json!("1"),
            json!("true"),
        ]);
        out.extend(
            shared_hostile_raw()
                .iter()
                .filter_map(|raw| serde_json::from_str::<Value>(raw).ok()),
        );
        out
    }

    pub(crate) fn shared_hostile_raw() -> Vec<String> {
        static RAW: std::sync::OnceLock<Vec<String>> = std::sync::OnceLock::new();
        RAW.get_or_init(|| {
            let script = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../scripts/security/hostile-inputs.mjs");
            let script = std::fs::canonicalize(script).expect("the shared hostile corpus is here");
            let program = "const { pathToFileURL } = await import('node:url'); \
                const corpus = await import(pathToFileURL(process.argv[1]).href); \
                process.stdout.write(JSON.stringify(corpus.HOSTILE_VALUES.map((entry) => JSON.stringify(entry.value) ?? 'null')));";
            let output = std::process::Command::new("node")
                .args(["--input-type=module", "-e", program])
                .arg(script)
                .output()
                .expect("node reads the shared hostile corpus");
            assert!(
                output.status.success(),
                "{}",
                String::from_utf8_lossy(&output.stderr)
            );
            let raw: Vec<String> = serde_json::from_slice(&output.stdout).expect("json");
            assert!(raw.len() > 40, "the corpus came back with {} values", raw.len());
            assert!(
                raw.iter().any(|r| r.contains("\\ud800")),
                "the corpus carries a lone surrogate"
            );
            raw
        })
        .clone()
    }

    fn safe_url(url: &str) -> bool {
        url.is_empty()
            || url == "about:blank"
            || url.starts_with("ardia://history")
            || url.starts_with("ardia://bookmarks")
            || url.starts_with("ardia://downloads")
            || url
                .strip_prefix("ardia://plugin/")
                .is_some_and(ardia_state::plugin_pages::valid_key)
            || ["http:", "https:", "file:"]
                .iter()
                .any(|p| url.to_ascii_lowercase().starts_with(p))
    }

    #[test]
    fn the_shared_hostile_inputs_change_nothing_through_the_new_parsers() {
        let hostile = shared_hostile_values();
        let state = ardia_state::BrowserState::default();
        for value in &hostile {
            for spec in SPECS {
                for (field, _) in spec.fields {
                    let mut op = Map::new();
                    op.insert("op".into(), json!(spec.name));
                    for required in spec.required {
                        op.insert((*required).into(), json!(["t1"]));
                    }
                    op.insert((*field).into(), value.clone());
                    let parsed = parse_ops(Some(&json!([op])));
                    let Ok(ops) = parsed else { continue };
                    for op in ops {
                        for url in op.list("urls") {
                            assert!(
                                safe_url(&url) && !url.contains('\u{0}'),
                                "{} {field} let {url:?} through",
                                spec.name
                            );
                        }
                        for key in ["name", "title"] {
                            if let Some(text) = op.text(key) {
                                assert!(
                                    !text.chars().any(|c| (c as u32) < 0x20 || c == '\u{7f}'),
                                    "{key} let {text:?} through"
                                );
                            }
                        }
                        if let Some(icon) = op.text("icon") {
                            assert!(
                                icon.starts_with("symbol:") || icon.chars().count() <= 16,
                                "icon {icon:?}"
                            );
                            assert!(!icon.contains(['/', '\\', '\u{0}']), "icon {icon:?}");
                        }
                    }
                }
            }
            let _ = parse_ops(Some(value));
            let _ = parse_ops(Some(&json!([value])));
            if let Some(text) = value.as_str()
                && let Ok(url) = openable_url(text)
            {
                assert!(
                    safe_url(&url) && !url.contains('\u{0}'),
                    "openable_url let {url:?} through"
                );
            }
            for key in ["events", "fullUrls", "idle", "hooks", "x"] {
                let _ = crate::control_events::parse_subscription(&json!({ key: value }));
                let _ = crate::control_events::parse_subscription(
                    &json!({ "events": [value], key: value }),
                );
            }
            for key in ["window", "profile", "usage", "x"] {
                let _ = crate::control_workspace::workspace_ask(&state, &json!({ key: value }));
            }
            let takes = [
                crate::control_tabs::Param {
                    name: "session",
                    ty: crate::control_tabs::Ty::Session,
                },
                crate::control_tabs::Param {
                    name: "tabs",
                    ty: crate::control_tabs::Ty::Ids(32),
                },
                crate::control_tabs::Param {
                    name: "seconds",
                    ty: crate::control_tabs::Ty::Int(1, 300),
                },
            ];
            for key in ["session", "tabs", "seconds", "x"] {
                let problem = crate::control_tabs::schema_problem(
                    "tabs.hold",
                    &json!({ "session": "s", "tabs": ["t"], key: value }),
                    &takes,
                    &["session", "tabs"],
                );
                if key == "session" && problem.is_none() {
                    let session = value.as_str().expect("a string");
                    assert!(
                        session
                            .bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b)),
                        "{session:?}"
                    );
                }
            }
        }
    }
}
