use std::sync::LazyLock;

use regex::Regex;
use serde_json::{Value, json};

use super::source_maps::{Resolver, original_position_for, safe_whole, text, utf16_slice};

pub const MAX_CAUSE_DEPTH: usize = 16;
pub const MAX_FRAMES: usize = 64;
const MAX_TEXT: usize = 4096;

pub const CAUSE_CHAIN_FUNCTION: &str = "function(){const out=[];const seen=new Set();let e=this;let more=true;while(more&&out.length<16&&!seen.has(e)){if(e!==null&&typeof e==='object')seen.add(e);let name='',message='',stack=null;try{name=e===null||e===undefined?'':String(e.name??'')}catch{}try{message=e===null?'null':e===undefined?'undefined':String(e.message??e)}catch{}try{stack=e!==null&&e!==undefined&&typeof e.stack==='string'?e.stack.slice(0,16384):null}catch{}out.push({name,message,stack});try{more=e!==null&&typeof e==='object'&&'cause' in e;e=more?e.cause:undefined}catch{more=false}}return out}";

#[derive(Clone, Debug, PartialEq)]
pub struct Frame {
    pub function_name: Option<String>,
    pub url: String,
    pub line: i64,
    pub column: i64,
    pub asynchronous: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Link {
    pub name: Option<String>,
    pub message: Option<String>,
    pub frames: Vec<Frame>,
}

static LOCATION: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^((?:[a-z][A-Za-z0-9_+.-]*:)?\S+?):([0-9]+):([0-9]+)$").expect("location")
});
static FRAME_PREFIX: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\s*at (?:(async) )?").expect("prefix"));
static MESSAGE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^([A-Za-z_$][A-Za-z0-9_$]*): ([\s\S]*)$").expect("message"));

fn field<'a>(value: Option<&'a Value>, key: &str) -> Option<&'a Value> {
    value.and_then(Value::as_object).and_then(|f| f.get(key))
}

fn non_empty(value: Option<String>) -> Option<String> {
    value.filter(|s| !s.is_empty())
}

fn location_of(text: &str) -> Option<(String, i64, i64)> {
    let found = LOCATION.captures(text)?;
    let line: i64 = found[2].parse().ok()?;
    let column: i64 = found[3].parse().ok()?;
    let safe = 9_007_199_254_740_991;
    (line >= 1 && column >= 1 && line <= safe && column <= safe)
        .then(|| (found[1].to_owned(), line, column))
}

fn frame_of_line(line: &str) -> Option<Frame> {
    let prefix = FRAME_PREFIX.captures(line)?;
    let whole = prefix.get(0)?;
    let asynchronous = prefix.get(1).is_some();
    let body = line[whole.end()..].trim_end();
    let mut function_name: Option<String> = None;
    let mut location = body.to_owned();
    if body.ends_with(')') {
        match body.rfind(" (") {
            Some(open) if open > 0 => {
                function_name = Some(body[..open].to_owned());
                location = body[open + 2..body.len() - 1].to_owned();
            }
            _ if body.starts_with('(') => location = body[1..body.len() - 1].to_owned(),
            _ => {}
        }
    }
    let mut found = location_of(&location);
    if found.is_none() && function_name.is_some() {
        for (at, _) in body.match_indices(" (") {
            let inner = body
                .get(at + 2..body.len().saturating_sub(1))
                .unwrap_or_default();
            if let Some(hit) = location_of(inner) {
                function_name = Some(body[..at].to_owned());
                found = Some(hit);
                break;
            }
        }
    }
    let (url, line, column) = found?;
    Some(Frame {
        function_name: non_empty(function_name).map(|f| utf16_slice(&f, 512)),
        url: utf16_slice(&url, 2048),
        line,
        column,
        asynchronous: asynchronous.then(|| "await".to_owned()),
    })
}

pub fn frames_of_stack(stack: &str) -> Vec<Frame> {
    let mut frames = Vec::new();
    for line in stack.split('\n').take(512) {
        if let Some(frame) = frame_of_line(&utf16_slice(line, 4096)) {
            frames.push(frame);
            if frames.len() >= MAX_FRAMES {
                break;
            }
        }
    }
    frames
}

fn frames_of_cdp(stack_trace: Option<&Value>) -> Vec<Frame> {
    let mut frames = Vec::new();
    let mut current = stack_trace;
    let mut asynchronous: Option<String> = None;
    let mut depth = 0;
    while current.is_some_and(Value::is_object) && depth < 32 && frames.len() < MAX_FRAMES {
        for frame in field(current, "callFrames")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let url = non_empty(text(field(Some(frame), "url"), 2048));
            let line = safe_whole(field(Some(frame), "lineNumber"));
            let column = safe_whole(field(Some(frame), "columnNumber"));
            let (Some(url), Some(line), Some(column)) = (url, line, column) else {
                continue;
            };
            frames.push(Frame {
                function_name: non_empty(text(field(Some(frame), "functionName"), 512)),
                url,
                line: line + 1,
                column: column + 1,
                asynchronous: asynchronous.clone(),
            });
            if frames.len() >= MAX_FRAMES {
                break;
            }
        }
        let parent = field(current, "parent");
        asynchronous = Some(
            non_empty(text(field(parent, "description"), 128)).unwrap_or_else(|| "async".into()),
        );
        current = parent;
        depth += 1;
    }
    frames
}

fn message_of(description: Option<&str>) -> (Option<String>, Option<String>) {
    let Some(description) = description.filter(|d| !d.is_empty()) else {
        return (None, None);
    };
    let head = description.split('\n').next().unwrap_or_default();
    match MESSAGE.captures(head) {
        Some(found) => (Some(found[1].to_owned()), Some(found[2].to_owned())),
        None => (None, Some(head.to_owned())),
    }
}

fn link_of(value: &Value) -> Link {
    let stack = text(field(Some(value), "stack"), 65536);
    let (parsed_name, parsed_message) = message_of(stack.as_deref());
    Link {
        name: text(field(Some(value), "name"), 256).or(parsed_name),
        message: text(field(Some(value), "message"), MAX_TEXT).or(parsed_message),
        frames: stack
            .as_deref()
            .filter(|s| !s.is_empty())
            .map(frames_of_stack)
            .unwrap_or_default(),
    }
}

fn links_of_list(list: &[Value]) -> Vec<Link> {
    list.iter()
        .filter(|v| v.is_object())
        .take(MAX_CAUSE_DEPTH)
        .map(link_of)
        .collect()
}

fn js_string(value: &Value) -> String {
    match value {
        Value::Null => "null".into(),
        Value::String(s) => s.clone(),
        Value::Bool(b) => b.to_string(),
        Value::Number(n) => match n.as_f64() {
            Some(f) if f.fract() == 0.0 && f.abs() < 1e21 => format!("{}", f as i64),
            _ => n.to_string(),
        },
        other => other.to_string(),
    }
}

fn raw_chain_of(input: &Value) -> Vec<Link> {
    let given = Some(input);
    let details = field(given, "exceptionDetails")
        .filter(|d| !d.is_null())
        .or_else(|| {
            (field(given, "stackTrace").is_some() && field(given, "exception").is_some())
                .then_some(input)
        });
    if let Some(details) = details.filter(|d| d.is_object()) {
        let exception = field(Some(details), "exception");
        let description = text(field(exception, "description"), MAX_TEXT);
        let fallback = text(field(Some(details), "text"), MAX_TEXT);
        let (name, message) = message_of(description.as_deref().or(fallback.as_deref()));
        let cdp = frames_of_cdp(field(Some(details), "stackTrace"));
        let frames = if !cdp.is_empty() {
            cdp
        } else {
            description
                .as_deref()
                .filter(|d| !d.is_empty())
                .map(frames_of_stack)
                .unwrap_or_default()
        };
        let head = Link {
            name: text(field(exception, "className"), 256).or(name),
            message,
            frames,
        };
        let mut out = vec![head];
        if let Some(causes) = field(given, "causes").and_then(Value::as_array) {
            out.extend(links_of_list(causes.get(1..).unwrap_or_default()));
        }
        return out;
    }
    if let Some(list) = input.as_array() {
        return links_of_list(list);
    }
    let mut links = Vec::new();
    let mut current = field(given, "error")
        .filter(|e| !e.is_null())
        .unwrap_or(input)
        .clone();
    loop {
        if links.len() >= MAX_CAUSE_DEPTH {
            break;
        }
        if !current.is_object() {
            if !current.is_array() {
                links.push(Link {
                    name: None,
                    message: Some(utf16_slice(&js_string(&current), MAX_TEXT)),
                    frames: Vec::new(),
                });
            }
            break;
        }
        links.push(link_of(&current));
        match current.get("cause") {
            Some(cause) => current = cause.clone(),
            None => break,
        }
    }
    links
}

pub fn chain_of(input: &Value) -> Vec<Link> {
    raw_chain_of(input)
        .into_iter()
        .filter(|l| l.name.is_some() || l.message.is_some() || !l.frames.is_empty())
        .collect()
}

pub fn resolve_chain(chain: &[Link], resolver: &mut Resolver) -> Value {
    Value::Array(
        chain
            .iter()
            .map(|link| {
                let frames: Vec<Value> = link
                    .frames
                    .iter()
                    .map(|frame| {
                        let original = resolver.map_for(&frame.url, None).and_then(|map| {
                            original_position_for(&map, frame.line - 1, frame.column - 1)
                        });
                        json!({
                            "functionName": frame.function_name,
                            "url": frame.url,
                            "line": frame.line,
                            "column": frame.column,
                            "async": frame.asynchronous,
                            "original": original.map(|o| o.to_json()),
                        })
                    })
                    .collect();
                json!({ "name": link.name, "message": link.message, "frames": frames })
            })
            .collect(),
    )
}
