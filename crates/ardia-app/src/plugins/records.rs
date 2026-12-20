use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde_json::{Map, Value};
use sha2::{Digest, Sha256};

use super::folders::is_name;

pub const PLUGINS_DOC: &str = "plugins.json";
const VERSION: i64 = 1;

pub fn approval_hash(text: &str, folder_id: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(text.as_bytes());
    hasher.update([0u8]);
    hasher.update(folder_id.as_bytes());
    hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn is_hash(text: &str) -> bool {
    text.len() == 64
        && text
            .chars()
            .all(|c| c.is_ascii_digit() || ('a'..='f').contains(&c))
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct PluginRecord {
    pub enabled: bool,
    pub approved: Option<String>,
}

impl PluginRecord {
    fn from_raw(raw: &Map<String, Value>) -> PluginRecord {
        let approved = raw
            .get("approved")
            .and_then(Value::as_str)
            .filter(|h| is_hash(h))
            .map(str::to_owned);
        PluginRecord {
            enabled: raw.get("enabled") == Some(&Value::Bool(true)) && approved.is_some(),
            approved,
        }
    }
}

pub fn parse_records(json: Option<&str>) -> BTreeMap<String, PluginRecord> {
    let Some(doc) = json.and_then(|text| serde_json::from_str::<Value>(text).ok()) else {
        return BTreeMap::new();
    };
    if doc
        .get("version")
        .and_then(Value::as_i64)
        .is_some_and(|v| v > VERSION)
    {
        return BTreeMap::new();
    }
    let Some(plugins) = doc.get("plugins").and_then(Value::as_object) else {
        return BTreeMap::new();
    };
    plugins
        .iter()
        .filter(|(name, _)| is_name(name))
        .filter_map(|(name, raw)| {
            raw.as_object()
                .map(|raw| (name.clone(), PluginRecord::from_raw(raw)))
        })
        .collect()
}

pub fn records_path(data_dir: &Path) -> PathBuf {
    data_dir.join(PLUGINS_DOC)
}

pub fn read_records(data_dir: &Path) -> BTreeMap<String, PluginRecord> {
    parse_records(
        std::fs::read_to_string(records_path(data_dir))
            .ok()
            .as_deref(),
    )
}

pub fn forget_record(data_dir: &Path, name: &str) -> Result<(), String> {
    let path = records_path(data_dir);
    let raw = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(format!("couldn't read {}: {error}", path.display())),
    };
    let Ok(mut doc) = serde_json::from_str::<Value>(&raw) else {
        return Ok(());
    };
    let Some(plugins) = doc.get_mut("plugins").and_then(Value::as_object_mut) else {
        return Ok(());
    };
    if plugins.remove(name).is_none() {
        return Ok(());
    }
    let bytes = serde_json::to_vec(&doc).map_err(|error| error.to_string())?;
    ardia_fs::durable::replace(&path, &bytes, ardia_fs::durable::Options::PLAIN)
        .map_err(|error| format!("couldn't update {}: {error}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hashes_match_the_swift_approval_formula() {
        assert_eq!(
            approval_hash("{}", "official-abc"),
            "245ca8165ef6b474984174a25d828daeda0563980cb68cf043c90867594aebac"
        );
        assert_eq!(approval_hash("a", "b").len(), 64);
        assert_ne!(approval_hash("a", "b"), approval_hash("a", "c"));
    }

    #[test]
    fn records_read_only_approved_entries_with_valid_names() {
        let hash = "a".repeat(64);
        let text = format!(
            r#"{{"plugins":{{"cli":{{"enabled":true,"approved":"{hash}","extra":7}},"Bad Name":{{}},"off":{{"enabled":true,"approved":"short"}}}},"version":1}}"#
        );
        let records = parse_records(Some(&text));
        assert_eq!(records.len(), 2);
        assert!(records["cli"].enabled);
        assert_eq!(records["cli"].approved.as_deref(), Some(hash.as_str()));
        assert!(!records["off"].enabled);
        assert!(records["off"].approved.is_none());
        let newer = format!(
            r#"{{"plugins":{{"cli":{{"enabled":true,"approved":"{hash}"}}}},"version":2}}"#
        );
        assert!(parse_records(Some(&newer)).is_empty());
    }

    #[test]
    fn forgetting_a_legacy_record_removes_only_that_plugin() {
        let dir = tempfile::tempdir().unwrap();
        let hash = "a".repeat(64);
        std::fs::write(
            records_path(dir.path()),
            format!(
                r#"{{"plugins":{{"cli":{{"enabled":true,"approved":"{hash}"}},"other":{{"enabled":true,"approved":"{hash}"}}}},"version":1}}"#
            ),
        )
        .unwrap();
        forget_record(dir.path(), "cli").unwrap();
        let left = read_records(dir.path());
        assert!(!left.contains_key("cli"));
        assert!(left["other"].enabled);
        forget_record(dir.path(), "missing").unwrap();
    }
}
