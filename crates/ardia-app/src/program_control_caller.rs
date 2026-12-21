use ardia_ui::window::page_overlays::ControlCaller;
use serde_json::{Value, json};

pub(crate) const MAX_NAME: usize = 40;
pub(crate) const MAX_TITLE: usize = 80;
const MAX_APP_PATH: usize = 1024;

pub enum TitleUpdate {
    Keep,
    Clear,
    Set(String),
}

impl TitleUpdate {
    pub(crate) fn apply(self, caller: &mut ControlCaller) {
        match self {
            TitleUpdate::Keep => {}
            TitleUpdate::Clear => caller.title = None,
            TitleUpdate::Set(value) => caller.title = Some(value),
        }
    }
}

fn clean_text(raw: &str, max: usize) -> Option<String> {
    let visible: String = raw
        .chars()
        .map(|c| if c.is_whitespace() { ' ' } else { c })
        .filter(|c| !c.is_control() && !is_format(*c))
        .collect();
    let flat = visible.split_whitespace().collect::<Vec<_>>().join(" ");
    let text: String = flat.chars().take(max).collect();
    let text = text.trim().to_owned();
    (!text.is_empty()).then_some(text)
}

fn clean_name(raw: &str) -> Option<String> {
    clean_text(raw, MAX_NAME)
}

pub fn clean_control_title(raw: &str) -> Option<String> {
    clean_text(raw, MAX_TITLE)
}

fn canonical_agent(raw: &str) -> Option<&'static str> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "claude" | "claude-code" | "claude code" => Some("Claude Code"),
        "codex" => Some("Codex"),
        "cursor" | "cursor-agent" | "cursor agent" => Some("Cursor Agent"),
        "gemini" | "gemini-cli" | "gemini cli" => Some("Gemini CLI"),
        "opencode" | "open-code" => Some("OpenCode"),
        "copilot" | "copilot-cli" | "copilot cli" => Some("Copilot CLI"),
        "t3-code" | "t3 code" => Some("T3 Code"),
        "hermes" => Some("Hermes"),
        "openclaw" => Some("OpenClaw"),
        "herdr" => Some("Herdr"),
        "orca" => Some("Orca"),
        "antigravity" => Some("Antigravity"),
        "aider" => Some("Aider"),
        "amp" => Some("Amp"),
        "goose" => Some("Goose"),
        "crush" => Some("Crush"),
        "droid" => Some("Droid"),
        "qwen" | "qwen-code" | "qwen code" => Some("Qwen Code"),
        "kiro" | "kiro-cli" => Some("Kiro"),
        "cline" => Some("Cline"),
        _ => None,
    }
}

fn is_format(c: char) -> bool {
    matches!(c, '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2060}'..='\u{2064}' | '\u{FEFF}')
}

fn clean_app(raw: &str) -> Option<String> {
    if raw.len() > MAX_APP_PATH || !raw.starts_with('/') || !raw.ends_with(".app") || raw.len() < 6
    {
        return None;
    }
    let parts: Vec<&str> = raw.split('/').collect();
    if parts.iter().any(|part| *part == ".." || *part == ".") {
        return None;
    }
    let (_, parents) = parts.split_last()?;
    (!parents.iter().any(|part| part.ends_with(".app"))).then(|| raw.to_owned())
}

pub fn parse_control_caller(raw: &Value) -> Option<ControlCaller> {
    let agent = raw.get("agent").and_then(Value::as_str).and_then(|value| {
        canonical_agent(value)
            .map(str::to_owned)
            .or_else(|| clean_name(value))
    });
    let name = agent.or_else(|| {
        raw.get("name").and_then(Value::as_str).and_then(|value| {
            canonical_agent(value)
                .map(str::to_owned)
                .or_else(|| clean_name(value))
        })
    })?;
    let app = raw.get("app").and_then(Value::as_str).and_then(clean_app);
    let title = raw
        .get("title")
        .and_then(Value::as_str)
        .and_then(clean_control_title);
    Some(ControlCaller { name, app, title })
}

pub(crate) fn hello_params() -> Value {
    json!({ "type": "object", "properties": {
        "protocol": { "type": "integer", "minimum": 1 },
        "caller": { "type": "object", "properties": { "name": { "type": "string" }, "agent": { "type": "string" }, "app": { "type": "string" }, "title": { "type": "string" } } }
    }, "additionalProperties": false })
}

pub(crate) fn caller_params() -> Value {
    json!({ "type": "object", "properties": {
        "caller": { "type": ["object", "null"], "properties": { "name": { "type": "string" }, "agent": { "type": "string" }, "app": { "type": "string" }, "title": { "type": "string" } } },
        "title": { "type": ["string", "null"] }
    }, "additionalProperties": false })
}
