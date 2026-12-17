use std::path::{Path, PathBuf};

use serde_json::Value;

use super::{MANIFEST_FILE, MANIFEST_LIMIT};
use crate::plugins::folders::{OFFICIAL_PREFIX, PinEntry, read_regular_capped};

pub const SOURCE_KEY: &str = "officialPluginsFrom";
const INSTANCE_KEYS: [&str; 15] = [
    "jsLocation",
    "chromiumSwitches",
    "downloadsDir",
    "updateFeed",
    "allowAudio",
    "allowOcclusion",
    "releaseNotes",
    "cliHome",
    "cliBinDir",
    "cliUrl",
    "syncFolder",
    "sharedFolders",
    "importSourceDir",
    "importSafariHome",
    SOURCE_KEY,
];

pub fn is_sha(text: &str) -> bool {
    text.len() == 64
        && text
            .chars()
            .all(|c| c.is_ascii_digit() || ('a'..='f').contains(&c))
}

pub fn folder_id(sha: &str) -> String {
    format!("{OFFICIAL_PREFIX}{sha}")
}

pub fn sha_of_folder_id(id: &str) -> Option<&str> {
    id.strip_prefix(OFFICIAL_PREFIX).filter(|s| is_sha(s))
}

const COMMA_KEYS: [&str; 11] = [
    "chromiumSwitches",
    "downloadsDir",
    "updateFeed",
    "cliHome",
    "cliBinDir",
    "cliUrl",
    "syncFolder",
    "sharedFolders",
    "importSourceDir",
    "importSafariHome",
    SOURCE_KEY,
];

pub fn instance_value(text: &str, key: &str) -> Option<String> {
    let mut pieces: Vec<String> = Vec::new();
    let mut previous: Option<String> = None;
    for piece in text.split(',') {
        let head = piece.split('=').next().unwrap_or("").trim().to_owned();
        if !INSTANCE_KEYS.contains(&head.as_str())
            && previous.as_deref().is_some_and(|p| COMMA_KEYS.contains(&p))
        {
            if let Some(last) = pieces.last_mut() {
                last.push(',');
                last.push_str(piece);
            }
            continue;
        }
        pieces.push(piece.to_owned());
        previous = Some(head);
    }
    pieces.iter().find_map(|piece| {
        let (name, value) = piece.split_once('=')?;
        let value = value.trim();
        (name.trim() == key && !value.is_empty()).then(|| value.to_owned())
    })
}

pub fn instance_source(text: &str) -> Option<PathBuf> {
    instance_value(text, SOURCE_KEY)
        .map(|value| PathBuf::from(value.strip_prefix("file://").unwrap_or(&value)))
}

pub fn read_manifest_text(folder: &Path) -> Option<String> {
    read_regular_capped(&folder.join(MANIFEST_FILE), MANIFEST_LIMIT).ok()
}

pub fn claimed_programs(text: &str) -> Vec<String> {
    let Ok(doc) = serde_json::from_str::<Value>(text) else {
        return Vec::new();
    };
    doc.get("contributes")
        .and_then(|c| c.get("programs"))
        .or_else(|| doc.get("programs"))
        .and_then(Value::as_array)
        .map(|list| {
            list.iter()
                .filter(|p| p.get("claim") == Some(&Value::Bool(true)))
                .filter_map(|p| p.get("name").and_then(Value::as_str).map(str::to_owned))
                .collect()
        })
        .unwrap_or_default()
}

pub fn refusal(text: &str, entry: &PinEntry, pin: &[PinEntry]) -> Option<String> {
    let doc = serde_json::from_str::<Value>(text).ok();
    let field = |key: &str| {
        doc.as_ref()
            .and_then(|d| d.get(key))
            .and_then(Value::as_str)
    };
    if field("name") != Some(entry.name.as_str()) {
        return Some(format!("its plugin.json isn't the {} plugin", entry.name));
    }
    if field("version") != Some(entry.version.as_str()) {
        return Some(format!(
            "its plugin.json isn't version {}, the one this Ardia pins",
            entry.version
        ));
    }
    for program in claimed_programs(text) {
        if !entry.reserved_programs.contains(&program) {
            return Some(format!(
                "it claims {program}, which this Ardia doesn't reserve for it"
            ));
        }
        let owner = pin
            .iter()
            .find(|e| e.reserved_programs.contains(&program))
            .map(|e| e.name.as_str());
        if owner != Some(entry.name.as_str()) {
            return Some(format!(
                "it claims {program}, which Ardia's signed list doesn't give it"
            ));
        }
    }
    None
}
