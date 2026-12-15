use serde_json::{Map, Value};

use ardia_state::docks::{DockEdge, valid_panel_id};
use ardia_ui::chrome_slots::{Composition, MAX_PANEL_TITLE_BYTES, SlotId};

use super::capabilities::read_capabilities;
pub use super::capabilities::{Capabilities, Capability, CapabilitySet};
use super::contributions::{self, Contributions};
use super::program_decls::{self, TelemetryDisclosure};

pub const MANIFEST_VERSION: i64 = 3;
pub const HOST_API_VERSION: u32 = 1;
pub const MANIFEST_FILE: &str = "plugin.json";
pub const MAX_MANIFEST_BYTES: u64 = 256 * 1024;
pub const MAX_ID_BYTES: usize = 64;
pub const MAX_ENTRY_BYTES: usize = 256;
pub const MAX_DETAILS: usize = 32;
pub const MAX_DETAIL_BYTES: usize = 256;
pub const MAX_DOCKS: usize = 8;
pub const MAX_SLOTS: usize = SlotId::ALL.len();
pub const MAX_SHORTCUTS: usize = 64;
pub const MAX_COMMANDS: usize = 64;
pub const ENTRY_EXTENSIONS: &[&str] = &["ts", "tsx", "js", "jsx", "mjs"];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DockDecl {
    pub id: String,
    pub title: String,
    pub edge: DockEdge,
    pub view: String,
    pub export: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SlotDecl {
    pub key: Option<String>,
    pub slot: SlotId,
    pub mode: Composition,
    pub view: String,
    pub export: String,
    pub priority: i32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShortcutDecl {
    pub command: String,
    pub keys: String,
    pub when: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommandDecl {
    pub id: String,
    pub title: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ManifestV3 {
    pub id: String,
    pub name: String,
    pub version: String,
    pub api_version: u32,
    pub description: String,
    pub main: Option<String>,
    pub capabilities: Capabilities,
    pub docks: Vec<DockDecl>,
    pub slots: Vec<SlotDecl>,
    pub shortcuts: Vec<ShortcutDecl>,
    pub commands: Vec<CommandDecl>,
    pub contributions: Contributions,
    pub official: bool,
    pub always_on: bool,
    pub telemetry: Option<TelemetryDisclosure>,
}

impl ManifestV3 {
    pub fn capability_hash(&self) -> String {
        use sha2::{Digest, Sha256};
        let mut hasher = Sha256::new();
        let feed = |hasher: &mut Sha256, text: &str| {
            hasher.update((text.len() as u64).to_le_bytes());
            hasher.update(text.as_bytes());
        };
        for identity in [&self.id, &self.name, &self.description] {
            feed(&mut hasher, identity);
        }
        hasher.update(serde_json::to_vec(&self.capabilities).unwrap_or_default());
        hasher.update((self.docks.len() as u64).to_le_bytes());
        for dock in &self.docks {
            feed(&mut hasher, &dock.id);
            feed(&mut hasher, &dock.title);
            feed(&mut hasher, dock.edge.as_str());
            feed(&mut hasher, &dock.view);
            feed(&mut hasher, &dock.export);
        }
        hasher.update((self.slots.len() as u64).to_le_bytes());
        for slot in &self.slots {
            feed(&mut hasher, slot.slot.as_str());
            hasher.update([slot.mode as u8]);
            feed(&mut hasher, &slot.view);
            feed(&mut hasher, &slot.export);
            hasher.update(slot.priority.to_le_bytes());
            if let Some(key) = &slot.key {
                feed(&mut hasher, key);
            }
        }
        hasher.update((self.shortcuts.len() as u64).to_le_bytes());
        for shortcut in &self.shortcuts {
            feed(&mut hasher, &shortcut.command);
            feed(&mut hasher, &shortcut.keys);
            match &shortcut.when {
                Some(when) => {
                    hasher.update([1]);
                    feed(&mut hasher, when);
                }
                None => hasher.update([0]),
            }
        }
        hasher.update((self.commands.len() as u64).to_le_bytes());
        for command in &self.commands {
            feed(&mut hasher, &command.id);
            feed(&mut hasher, &command.title);
        }
        if self.contributions != Contributions::default() {
            let contributed = serde_json::to_string(&self.contributions).unwrap_or_default();
            feed(&mut hasher, &contributed);
        }
        if self.official || self.always_on || self.telemetry.is_some() {
            hasher.update([u8::from(self.official), u8::from(self.always_on)]);
            let telemetry = serde_json::to_string(&self.telemetry).unwrap_or_default();
            feed(&mut hasher, &telemetry);
        }
        let digest = hasher.finalize();
        digest.iter().map(|byte| format!("{byte:02x}")).collect()
    }

    pub fn needs_ui_overrides(&self) -> bool {
        self.capabilities.has(Capability::UiOverrides)
            || !self.contributions.themes.is_empty()
            || self
                .slots
                .iter()
                .any(|slot| matches!(slot.mode, Composition::Wrap | Composition::Replace))
    }
}

pub fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= MAX_ID_BYTES
        && id.starts_with(|c: char| c.is_ascii_lowercase() || c.is_ascii_digit())
        && id
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

pub fn valid_entry(path: &str) -> bool {
    let extension_ok = path
        .rsplit_once('.')
        .is_some_and(|(_, extension)| ENTRY_EXTENSIONS.contains(&extension));
    !path.is_empty()
        && path.len() <= MAX_ENTRY_BYTES
        && extension_ok
        && !path.starts_with('/')
        && path.split('/').all(|part| {
            !part.is_empty()
                && part != "."
                && part != ".."
                && !part.starts_with('~')
                && !part.contains(['\\', ':', '\0', '?'])
                && !part.chars().any(char::is_control)
        })
}

pub fn valid_command(command: &str) -> bool {
    !command.is_empty()
        && command.len() <= 128
        && command
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | ':'))
}

pub fn declared_version(text: &str) -> Option<i64> {
    let doc: Value = serde_json::from_str(text).ok()?;
    doc.get("manifest")?.as_i64()
}

pub fn declares_v3(text: &str) -> bool {
    declared_version(text) == Some(MANIFEST_VERSION)
}

struct Reader<'a> {
    doc: &'a Map<String, Value>,
    problems: Vec<String>,
}

pub(super) fn clean_text(text: &str, max: usize) -> bool {
    text.len() <= max && !text.chars().any(char::is_control)
}

impl Reader<'_> {
    fn text(&mut self, key: &str, max: usize, required: bool) -> String {
        match self.doc.get(key) {
            None if !required => String::new(),
            Some(Value::String(text))
                if clean_text(text, max) && (!required || !text.is_empty()) =>
            {
                text.clone()
            }
            _ => {
                self.problems.push(format!(
                    "{key} must be text of at most {max} bytes with no control characters"
                ));
                String::new()
            }
        }
    }
}

pub(super) fn object_list<'a>(
    doc: &'a Map<String, Value>,
    key: &str,
    max: usize,
    problems: &mut Vec<String>,
) -> Vec<&'a Map<String, Value>> {
    match doc.get(key) {
        None => Vec::new(),
        Some(Value::Array(items)) if items.len() <= max => {
            let found: Vec<&Map<String, Value>> =
                items.iter().filter_map(Value::as_object).collect();
            if found.len() != items.len() {
                problems.push(format!("contributes.{key} must hold objects"));
            }
            found
        }
        Some(_) => {
            problems.push(format!("contributes.{key} must be a list of at most {max}"));
            Vec::new()
        }
    }
}

fn entry_field(
    item: &Map<String, Value>,
    key: &str,
    where_: &str,
    problems: &mut Vec<String>,
) -> String {
    match item.get(key).and_then(Value::as_str) {
        Some(path) if valid_entry(path) => path.to_owned(),
        _ => {
            problems.push(format!(
                "{where_}.{key} must be a relative .ts, .tsx, .js or .jsx path inside the plugin"
            ));
            String::new()
        }
    }
}

fn export_field(item: &Map<String, Value>, where_: &str, problems: &mut Vec<String>) -> String {
    match item.get("export") {
        None => "default".into(),
        Some(Value::String(name))
            if ardia_shell::host_module::is_identifier(name) || name == "default" =>
        {
            name.clone()
        }
        Some(_) => {
            problems.push(format!("{where_}.export must be a JavaScript export name"));
            "default".into()
        }
    }
}

fn read_docks(contributes: &Map<String, Value>, problems: &mut Vec<String>) -> Vec<DockDecl> {
    object_list(contributes, "docks", MAX_DOCKS, problems)
        .into_iter()
        .enumerate()
        .filter_map(|(index, item)| {
            let at = format!("contributes.docks[{index}]");
            let before = problems.len();
            let id = item.get("id").and_then(Value::as_str).unwrap_or_default();
            if !valid_panel_id(id) {
                problems.push(format!("{at}.id must be 1 to 128 bytes with no spaces"));
            }
            let title = item
                .get("title")
                .and_then(Value::as_str)
                .unwrap_or_default();
            if title.is_empty() || !clean_text(title, MAX_PANEL_TITLE_BYTES) {
                problems.push(format!("{at}.title must be 1 to 256 bytes"));
            }
            let edge = item
                .get("edge")
                .and_then(Value::as_str)
                .and_then(DockEdge::parse);
            if edge.is_none() {
                problems.push(format!("{at}.edge must be left, right, top or bottom"));
            }
            let view = entry_field(item, "view", &at, problems);
            let export = export_field(item, &at, problems);
            (problems.len() == before).then(|| DockDecl {
                id: id.to_owned(),
                title: title.to_owned(),
                edge: edge.unwrap_or(DockEdge::Right),
                view,
                export,
            })
        })
        .collect()
}

fn read_slots(contributes: &Map<String, Value>, problems: &mut Vec<String>) -> Vec<SlotDecl> {
    object_list(contributes, "slots", MAX_SLOTS, problems)
        .into_iter()
        .enumerate()
        .filter_map(|(index, item)| {
            let at = format!("contributes.slots[{index}]");
            let before = problems.len();
            let slot = item
                .get("slot")
                .and_then(Value::as_str)
                .and_then(SlotId::parse);
            if slot.is_none() {
                problems.push(format!(
                    "{at}.slot must name a chrome slot like sidebar.footer"
                ));
            }
            let key = match slot_key(slot, item.get("key")) {
                Ok(key) => key,
                Err(error) => {
                    problems.push(format!("{at}.{error}"));
                    None
                }
            };
            let mode = match item.get("mode") {
                None => Some(Composition::Append),
                Some(value) => value.as_str().and_then(Composition::parse),
            };
            if mode.is_none() {
                problems.push(format!(
                    "{at}.mode must be prepend, append, wrap or replace"
                ));
            }
            let priority = match item.get("priority") {
                None => Some(0),
                Some(value) => value
                    .as_i64()
                    .filter(|n| (-1000..=1000).contains(n))
                    .map(|n| n as i32),
            };
            if priority.is_none() {
                problems.push(format!(
                    "{at}.priority must be a whole number from -1000 to 1000"
                ));
            }
            let view = entry_field(item, "view", &at, problems);
            let export = export_field(item, &at, problems);
            (problems.len() == before).then(|| SlotDecl {
                key,
                slot: slot.unwrap_or(SlotId::SidebarFooter),
                mode: mode.unwrap_or(Composition::Append),
                view,
                export,
                priority: priority.unwrap_or(0),
            })
        })
        .collect()
}

fn read_shortcuts(
    contributes: &Map<String, Value>,
    problems: &mut Vec<String>,
) -> Vec<ShortcutDecl> {
    object_list(contributes, "shortcuts", MAX_SHORTCUTS, problems)
        .into_iter()
        .enumerate()
        .filter_map(|(index, item)| {
            let at = format!("contributes.shortcuts[{index}]");
            let command = item.get("command").and_then(Value::as_str).unwrap_or_default();
            let keys = item.get("keys").and_then(Value::as_str).unwrap_or_default();
            if !valid_command(command) {
                problems.push(format!("{at}.command must be a command id"));
                return None;
            }
            match ardia_ui::keybindings::plugins::parse_sequence(keys) {
                Ok(strokes) if ardia_ui::keybindings::plugins::chord_starts_with_modifier(&strokes) => {}
                _ => {
                    problems.push(format!(
                        "{at}.keys must be a key chord starting with Cmd, Ctrl, Alt or a function key"
                    ));
                    return None;
                }
            }
            let when = match item.get("when") {
                None => None,
                Some(Value::String(when)) if clean_text(when, 1024) => Some(when.clone()),
                Some(_) => {
                    problems.push(format!("{at}.when must be a when-clause"));
                    return None;
                }
            };
            Some(ShortcutDecl {
                command: command.to_owned(),
                keys: keys.to_owned(),
                when,
            })
        })
        .collect()
}

fn read_commands(contributes: &Map<String, Value>, problems: &mut Vec<String>) -> Vec<CommandDecl> {
    object_list(contributes, "commands", MAX_COMMANDS, problems)
        .into_iter()
        .enumerate()
        .filter_map(|(index, item)| {
            let id = item.get("id").and_then(Value::as_str).unwrap_or_default();
            let title = item
                .get("title")
                .and_then(Value::as_str)
                .unwrap_or_default();
            if !valid_command(id) || title.is_empty() || !clean_text(title, 128) {
                problems.push(format!(
                    "contributes.commands[{index}] needs an id and a title of at most 128 bytes"
                ));
                return None;
            }
            Some(CommandDecl {
                id: id.to_owned(),
                title: title.to_owned(),
            })
        })
        .collect()
}

pub fn parse(text: &str) -> Result<ManifestV3, Vec<String>> {
    if text.len() as u64 > MAX_MANIFEST_BYTES {
        return Err(vec![format!(
            "{MANIFEST_FILE} is over {} KB",
            MAX_MANIFEST_BYTES / 1024
        )]);
    }
    let doc: Value = serde_json::from_str(text)
        .map_err(|error| vec![format!("{MANIFEST_FILE} isn't valid JSON ({error})")])?;
    let Value::Object(doc) = doc else {
        return Err(vec![format!("{MANIFEST_FILE} must be an object")]);
    };
    if doc.get("manifest").and_then(Value::as_i64) != Some(MANIFEST_VERSION) {
        return Err(vec![format!("manifest must be {MANIFEST_VERSION}")]);
    }
    let mut reader = Reader {
        doc: &doc,
        problems: Vec::new(),
    };
    let id = reader.text("id", MAX_ID_BYTES, true);
    if !id.is_empty() && !valid_id(&id) {
        reader
            .problems
            .push("id must be lowercase letters, digits and dashes".into());
    }
    let name = reader.text("name", 80, true);
    let version = reader.text("version", 32, false);
    let api_version = match doc.get("apiVersion") {
        None => HOST_API_VERSION,
        Some(Value::Number(num)) if num.as_u64() == Some(u64::from(HOST_API_VERSION)) => {
            HOST_API_VERSION
        }
        Some(_) => {
            reader
                .problems
                .push(format!("apiVersion must be {HOST_API_VERSION}"));
            HOST_API_VERSION
        }
    };
    let description = reader.text("description", 300, false);
    let main = match doc.get("main") {
        None => None,
        Some(Value::String(path)) if valid_entry(path) => Some(path.clone()),
        Some(_) => {
            reader.problems.push(
                "main must be a relative .ts, .tsx, .js or .jsx path inside the plugin".into(),
            );
            None
        }
    };
    let mut problems = reader.problems;
    let metadata = program_decls::read_metadata(&doc, &mut problems);
    let capabilities = read_capabilities(doc.get("capabilities"), &mut problems);
    let empty = Map::new();
    let contributes = match doc.get("contributes") {
        None => &empty,
        Some(Value::Object(contributes)) => contributes,
        Some(_) => {
            problems.push("contributes must be an object".into());
            &empty
        }
    };
    let docks = read_docks(contributes, &mut problems);
    let slots = read_slots(contributes, &mut problems);
    for slot in &slots {
        if let Err(error) = check_page(&id, slot.slot, slot.mode, slot.key.as_deref()) {
            problems.push(error.into());
        }
    }
    let shortcuts = read_shortcuts(contributes, &mut problems);
    let commands = read_commands(contributes, &mut problems);
    let contributions = contributions::read(contributes, &mut problems);
    program_decls::check(
        &id,
        &metadata,
        &contributions.programs,
        capabilities.has(Capability::Programs),
        &mut problems,
    );
    if !contributions.extensions.is_empty() && !capabilities.has(Capability::Extensions) {
        problems.push("contributes.extensions needs capabilities.extensions".into());
    }
    if (!contributions.scripts.is_empty() || !contributions.styles.is_empty())
        && capabilities.scripts.is_none()
    {
        problems
            .push("contributes.scripts and contributes.styles need capabilities.scripts".into());
    }
    if !contributions.themes.is_empty() && !capabilities.has(Capability::UiOverrides) {
        problems.push("contributes.themes needs capabilities.uiOverrides".into());
    }
    if (!docks.is_empty() || !slots.is_empty()) && !capabilities.has(Capability::Chrome) {
        problems.push("contributes.docks and contributes.slots need capabilities.chrome".into());
    }
    if !shortcuts.is_empty() && !capabilities.has(Capability::Shortcuts) {
        problems.push("contributes.shortcuts needs capabilities.shortcuts".into());
    }
    if slots.iter().any(|slot| slot.slot == SlotId::WindowRoot)
        && !capabilities.has(Capability::WindowRoot)
    {
        problems.push("a window.root slot needs capabilities.windowRoot".into());
    }
    if slots
        .iter()
        .any(|slot| matches!(slot.mode, Composition::Wrap | Composition::Replace))
        && !capabilities.has(Capability::UiOverrides)
    {
        problems.push("wrap and replace slots need capabilities.uiOverrides".into());
    }
    if main.is_none()
        && docks.is_empty()
        && slots.is_empty()
        && contributions == Contributions::default()
    {
        problems.push("a plugin needs main, a dock, a slot or a contribution".into());
    }
    if !problems.is_empty() {
        return Err(problems
            .into_iter()
            .map(|problem| format!("{MANIFEST_FILE}: {problem}"))
            .collect());
    }
    Ok(ManifestV3 {
        id,
        name,
        version,
        api_version,
        description,
        main,
        capabilities,
        docks,
        slots,
        shortcuts,
        commands,
        contributions,
        official: metadata.official,
        always_on: metadata.always_on,
        telemetry: metadata.telemetry,
    })
}

#[cfg(test)]
#[path = "manifest_tests.rs"]
mod tests;

pub(super) fn slot_key(
    slot: Option<SlotId>,
    value: Option<&Value>,
) -> Result<Option<String>, &'static str> {
    match value {
        None => Ok(None),
        Some(Value::String(key))
            if slot.is_some_and(SlotId::accepts_key) && !key.is_empty() && key.len() <= 256 =>
        {
            Ok(Some(key.clone()))
        }
        Some(_) => Err("key requires an item slot and a 1 to 256 byte identifier"),
    }
}

pub(super) fn check_page(
    id: &str,
    slot: SlotId,
    mode: Composition,
    key: Option<&str>,
) -> Result<(), &'static str> {
    if slot == SlotId::PageRoot
        && (mode != Composition::Replace
            || !key.is_some_and(|key| {
                ardia_state::plugin_pages::valid_key(key)
                    && key.split_once('/').is_some_and(|(owner, _)| owner == id)
            }))
    {
        return Err(
            "page.root requires replace mode and a key of the form own-plugin-id/page-name",
        );
    }
    Ok(())
}
