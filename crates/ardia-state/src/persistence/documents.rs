use crate::air_traffic::{self, AirTrafficConfig, SourceApp};
use crate::bookmarks::{BookmarkNode, BookmarkTree};
use crate::closed::ParkedPins;
use crate::json::{self, Fields};
use crate::model::Millis;
use crate::omnibox::typed_redirects::{self, TypedRedirects};
use crate::persistence::{DataDir, Limits, PersistError, version_field, versioned};
use crate::settings::SettingsPatch;
use crate::shortcuts::{Platform, Shortcut};
use crate::sync::{self, SyncDoc};
use indexmap::IndexMap;
use serde::{Deserialize, Serialize};
use serde_json::Value;

mod download_history;

pub use download_history::{load_downloads, save_downloads};

pub const DOWNLOADS: &str = "downloads.json";
pub const DOWNLOADS_VERSION: u64 = 3;
pub const ONBOARDING: &str = "onboarding.json";
pub const ONBOARDING_VERSION: u64 = 1;
pub const LINK_SOURCES: &str = "link-sources.json";
pub const LINK_SOURCES_VERSION: u64 = 1;
pub const MAX_RECENT_APPS: usize = 20;
pub const BOOKMARKS_CACHE: &str = "bookmarks-cache.json";
pub const BOOKMARKS_CACHE_VERSION: u64 = 1;
pub const SHARED_FOLDERS: &str = "shared-folders.json";
pub const SHARED_FOLDERS_VERSION: u64 = 1;
pub const PINS_BACKUP: &str = "pins-backup.json";
pub const PINS_BACKUP_VERSION: u64 = 1;
pub const MAX_PIN_BACKUPS: usize = 20;
pub const BANGS: &str = "bangs.txt";
pub const CONFIG: &str = "config.json";

#[derive(Clone, Debug, PartialEq)]
pub enum DocRead {
    Missing,
    Usable { doc: Fields, from: u64 },
    Newer,
    Unusable(&'static str),
}

pub fn read_versioned(dir: &DataDir, name: &str, field: &str, version: u64) -> DocRead {
    let value = match dir.read_json(name, Limits::DOCUMENT) {
        Ok(None) => return DocRead::Missing,
        Ok(Some(value)) => value,
        Err(PersistError::Json(problem)) => return DocRead::Unusable(problem.code()),
        Err(_) => return DocRead::Unusable("unreadable"),
    };
    let Value::Object(doc) = value else {
        return DocRead::Unusable("shape");
    };
    match version_field(doc.get(field)) {
        Some(from) if from > version => DocRead::Newer,
        Some(from) => DocRead::Usable { doc, from },
        None => DocRead::Unusable("version"),
    }
}

fn usable(read: DocRead) -> Option<Fields> {
    match read {
        DocRead::Usable { doc, .. } => Some(doc),
        _ => None,
    }
}

enum VersionCheck {
    Missing,
    Usable,
    Newer,
    Unusable,
}

enum VersionProbe {
    Object(Option<Value>),
    NotObject,
}

struct FieldMatch<'a>(&'a str);

impl<'de> serde::de::DeserializeSeed<'de> for FieldMatch<'_> {
    type Value = bool;

    fn deserialize<D: serde::Deserializer<'de>>(self, deserializer: D) -> Result<bool, D::Error> {
        struct KeyVisitor<'a>(&'a str);

        impl serde::de::Visitor<'_> for KeyVisitor<'_> {
            type Value = bool;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("a JSON object key")
            }

            fn visit_str<E: serde::de::Error>(self, value: &str) -> Result<bool, E> {
                Ok(value == self.0)
            }
        }

        deserializer.deserialize_str(KeyVisitor(self.0))
    }
}

struct VersionSeed<'a>(&'a str);

impl<'de> serde::de::DeserializeSeed<'de> for VersionSeed<'_> {
    type Value = VersionProbe;

    fn deserialize<D: serde::Deserializer<'de>>(
        self,
        deserializer: D,
    ) -> Result<VersionProbe, D::Error> {
        struct ProbeVisitor<'a>(&'a str);

        impl<'de> serde::de::Visitor<'de> for ProbeVisitor<'_> {
            type Value = VersionProbe;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("a JSON document")
            }

            fn visit_bool<E: serde::de::Error>(self, _: bool) -> Result<VersionProbe, E> {
                Ok(VersionProbe::NotObject)
            }

            fn visit_i64<E: serde::de::Error>(self, _: i64) -> Result<VersionProbe, E> {
                Ok(VersionProbe::NotObject)
            }

            fn visit_u64<E: serde::de::Error>(self, _: u64) -> Result<VersionProbe, E> {
                Ok(VersionProbe::NotObject)
            }

            fn visit_f64<E: serde::de::Error>(self, _: f64) -> Result<VersionProbe, E> {
                Ok(VersionProbe::NotObject)
            }

            fn visit_str<E: serde::de::Error>(self, _: &str) -> Result<VersionProbe, E> {
                Ok(VersionProbe::NotObject)
            }

            fn visit_unit<E: serde::de::Error>(self) -> Result<VersionProbe, E> {
                Ok(VersionProbe::NotObject)
            }

            fn visit_seq<A: serde::de::SeqAccess<'de>>(
                self,
                mut seq: A,
            ) -> Result<VersionProbe, A::Error> {
                while seq.next_element::<serde::de::IgnoredAny>()?.is_some() {}
                Ok(VersionProbe::NotObject)
            }

            fn visit_map<A: serde::de::MapAccess<'de>>(
                self,
                mut map: A,
            ) -> Result<VersionProbe, A::Error> {
                let mut found = None;
                while let Some(matched) = map.next_key_seed(FieldMatch(self.0))? {
                    if matched {
                        found = Some(map.next_value::<Value>()?);
                    } else {
                        map.next_value::<serde::de::IgnoredAny>()?;
                    }
                }
                Ok(VersionProbe::Object(found))
            }
        }

        deserializer.deserialize_any(ProbeVisitor(self.0))
    }
}

fn check_versioned(dir: &DataDir, name: &str, field: &str, version: u64) -> VersionCheck {
    let bytes = match dir.read(name, Limits::DOCUMENT.max_bytes) {
        Ok(None) => return VersionCheck::Missing,
        Ok(Some(bytes)) => bytes,
        Err(_) => return VersionCheck::Unusable,
    };
    let probe =
        match crate::persistence::guard::parse_with(&bytes, Limits::DOCUMENT, VersionSeed(field)) {
            Ok(probe) => probe,
            Err(_) => return VersionCheck::Unusable,
        };
    let VersionProbe::Object(found) = probe else {
        return VersionCheck::Unusable;
    };
    match version_field(found.as_ref()) {
        Some(from) if from > version => VersionCheck::Newer,
        Some(_) => VersionCheck::Usable,
        None => VersionCheck::Unusable,
    }
}

pub fn write_versioned(
    dir: &DataDir,
    name: &str,
    field: &str,
    version: u64,
    value: Value,
) -> Result<bool, PersistError> {
    write_versioned_sized(dir, name, field, version, value).map(|written| written.is_some())
}

fn write_versioned_sized(
    dir: &DataDir,
    name: &str,
    field: &str,
    version: u64,
    value: Value,
) -> Result<Option<usize>, PersistError> {
    write_versioned_serializable(dir, name, field, version, &versioned(value, field, version))
}

fn write_versioned_serializable<T: Serialize>(
    dir: &DataDir,
    name: &str,
    field: &str,
    version: u64,
    body: &T,
) -> Result<Option<usize>, PersistError> {
    match check_versioned(dir, name, field, version) {
        VersionCheck::Newer => return Ok(None),
        VersionCheck::Unusable => {
            dir.keep_aside(name, crate::store::now_ms())?;
        }
        VersionCheck::Missing | VersionCheck::Usable => {}
    }
    let bytes = serde_json::to_vec(body).map_err(std::io::Error::other)?;
    dir.write_atomic(name, &bytes)?;
    Ok(Some(bytes.len()))
}

pub fn load_typed_redirects(dir: &DataDir) -> TypedRedirects {
    usable(read_versioned(
        dir,
        typed_redirects::DOCUMENT,
        "version",
        typed_redirects::VERSION,
    ))
    .map(|doc| TypedRedirects::from_value(&doc))
    .unwrap_or_default()
}

pub fn save_typed_redirects(dir: &DataDir, list: &TypedRedirects) -> Result<bool, PersistError> {
    write_versioned(
        dir,
        typed_redirects::DOCUMENT,
        "version",
        typed_redirects::VERSION,
        list.to_value(),
    )
}

pub fn load_air_traffic(dir: &DataDir) -> AirTrafficConfig {
    usable(read_versioned(
        dir,
        air_traffic::DOCUMENT,
        "version",
        air_traffic::VERSION,
    ))
    .map(|doc| AirTrafficConfig::from_value(&Value::Object(doc)))
    .unwrap_or_default()
}

pub fn save_air_traffic(dir: &DataDir, config: &AirTrafficConfig) -> Result<bool, PersistError> {
    write_versioned(
        dir,
        air_traffic::DOCUMENT,
        "version",
        air_traffic::VERSION,
        config.to_value(),
    )
}

pub fn load_recent_apps(dir: &DataDir) -> Vec<SourceApp> {
    let Some(doc) = usable(read_versioned(
        dir,
        LINK_SOURCES,
        "version",
        LINK_SOURCES_VERSION,
    )) else {
        return Vec::new();
    };
    let mut seen = std::collections::HashSet::new();
    doc.get("apps")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|v| {
            SourceApp::deserialize(v)
                .ok()
                .filter(|a| !a.name.trim().is_empty())
        })
        .filter(|a| {
            seen.insert(
                a.bundle_id
                    .clone()
                    .unwrap_or_else(|| format!("name:{}", a.name))
                    .to_lowercase(),
            )
        })
        .take(MAX_RECENT_APPS)
        .collect()
}

pub fn save_recent_apps(dir: &DataDir, apps: &[SourceApp]) -> Result<bool, PersistError> {
    write_versioned(
        dir,
        LINK_SOURCES,
        "version",
        LINK_SOURCES_VERSION,
        serde_json::json!({ "apps": &apps[..apps.len().min(MAX_RECENT_APPS)] }),
    )
}

pub fn load_bookmarks(dir: &DataDir, now: Millis) -> IndexMap<String, BookmarkTree> {
    let Some(doc) = usable(read_versioned(
        dir,
        BOOKMARKS_CACHE,
        "version",
        BOOKMARKS_CACHE_VERSION,
    )) else {
        return IndexMap::new();
    };
    let pending_map = doc.get("pending").and_then(Value::as_object);
    let pending_keys = doc.get("pendingKeys").and_then(Value::as_object);
    doc.get("trees")
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
        .map(|(profile, nodes)| {
            let nodes: Vec<BookmarkNode> = nodes
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|n| BookmarkNode::deserialize(n).ok())
                .collect();
            let pending: std::collections::HashSet<crate::ids::BookmarkId> = pending_map
                .and_then(|m| m.get(profile))
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .map(crate::ids::BookmarkId::new)
                .collect();
            (
                profile.clone(),
                BookmarkTree::from_nodes_with_pending(profile, nodes, pending, now)
                    .with_pending_engine_keys(
                        pending_keys
                            .and_then(|map| map.get(profile))
                            .and_then(Value::as_array)
                            .into_iter()
                            .flatten()
                            .filter_map(Value::as_str)
                            .map(crate::ids::BookmarkId::new),
                    ),
            )
        })
        .collect()
}

struct BookmarkNodes<'a>(&'a BookmarkTree);

impl Serialize for BookmarkNodes<'_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeSeq;
        let mut seq = serializer.serialize_seq(Some(self.0.len()))?;
        for node in self.0.nodes() {
            seq.serialize_element(node)?;
        }
        seq.end()
    }
}

struct BookmarkTreesMap<'a>(&'a IndexMap<&'a str, &'a BookmarkTree>);

impl Serialize for BookmarkTreesMap<'_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeMap;
        let mut map = serializer.serialize_map(Some(self.0.len()))?;
        for (profile, tree) in self.0 {
            map.serialize_entry(profile, &BookmarkNodes(tree))?;
        }
        map.end()
    }
}

struct BookmarksDocument<'a> {
    trees: &'a IndexMap<&'a str, &'a BookmarkTree>,
    pending: &'a IndexMap<&'a str, Vec<&'a str>>,
    pending_keys: &'a IndexMap<&'a str, Vec<&'a str>>,
    version: u64,
}

impl Serialize for BookmarksDocument<'_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeMap;
        let len =
            2 + usize::from(!self.pending.is_empty()) + usize::from(!self.pending_keys.is_empty());
        let mut map = serializer.serialize_map(Some(len))?;
        map.serialize_entry("trees", &BookmarkTreesMap(self.trees))?;
        if !self.pending.is_empty() {
            map.serialize_entry("pending", self.pending)?;
        }
        if !self.pending_keys.is_empty() {
            map.serialize_entry("pendingKeys", self.pending_keys)?;
        }
        map.serialize_entry("version", &self.version)?;
        map.end()
    }
}

pub fn save_bookmarks<'a>(
    dir: &DataDir,
    trees: impl IntoIterator<Item = (&'a String, &'a BookmarkTree)>,
) -> Result<bool, PersistError> {
    let mut tree_fields: IndexMap<&'a str, &'a BookmarkTree> = IndexMap::new();
    let mut pending_fields: IndexMap<&'a str, Vec<&'a str>> = IndexMap::new();
    let mut key_fields: IndexMap<&'a str, Vec<&'a str>> = IndexMap::new();
    for (k, t) in trees {
        let key = k.as_str();
        tree_fields.insert(key, t);
        if !t.pending_engine().is_empty() {
            let mut ids: Vec<&'a str> = t.pending_engine().iter().map(|id| id.as_str()).collect();
            ids.sort_unstable();
            pending_fields.insert(key, ids);
        }
        if !t.pending_engine_keys().is_empty() {
            let mut ids: Vec<&'a str> = t
                .pending_engine_keys()
                .iter()
                .map(|id| id.as_str())
                .collect();
            ids.sort_unstable();
            key_fields.insert(key, ids);
        }
    }
    let body = BookmarksDocument {
        trees: &tree_fields,
        pending: &pending_fields,
        pending_keys: &key_fields,
        version: BOOKMARKS_CACHE_VERSION,
    };
    write_versioned_serializable(
        dir,
        BOOKMARKS_CACHE,
        "version",
        BOOKMARKS_CACHE_VERSION,
        &body,
    )
    .map(|written| written.is_some())
}

pub fn load_sync(dir: &DataDir) -> SyncDoc {
    usable(read_versioned(
        dir,
        sync::DOCUMENT,
        "v",
        sync::DOCUMENT_VERSION,
    ))
    .map(|doc| SyncDoc::from_value(&Value::Object(doc)))
    .unwrap_or_default()
}

pub fn save_sync(dir: &DataDir, doc: &SyncDoc) -> Result<bool, PersistError> {
    write_versioned(
        dir,
        sync::DOCUMENT,
        "v",
        sync::DOCUMENT_VERSION,
        doc.to_value(),
    )
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Onboarding {
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "json::option_millis"
    )]
    pub started_at: Option<Millis>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "json::option_millis"
    )]
    pub completed_at: Option<Millis>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "json::lenient"
    )]
    pub step: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "json::lenient"
    )]
    pub source: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "json::lenient"
    )]
    pub preset: Option<String>,
    #[serde(flatten)]
    pub extra: Fields,
}

impl Onboarding {
    pub fn completed(&self) -> bool {
        self.completed_at.is_some()
    }
}

pub fn load_onboarding(dir: &DataDir) -> Option<Onboarding> {
    usable(read_versioned(
        dir,
        ONBOARDING,
        "version",
        ONBOARDING_VERSION,
    ))
    .map(|mut doc| {
        doc.shift_remove("version");
        Onboarding::deserialize(Value::Object(doc)).unwrap_or_default()
    })
}

pub fn update_onboarding(
    dir: &DataDir,
    update: impl FnOnce(&mut Onboarding),
) -> Result<bool, PersistError> {
    static UPDATE: parking_lot::Mutex<()> = parking_lot::Mutex::new(());
    let _updating = UPDATE.lock();
    let mut onboarding = load_onboarding(dir).unwrap_or_default();
    update(&mut onboarding);
    write_versioned(
        dir,
        ONBOARDING,
        "version",
        ONBOARDING_VERSION,
        serde_json::to_value(onboarding).unwrap_or(Value::Null),
    )
}

#[derive(Clone, Debug, PartialEq)]
pub struct SharedFolder {
    pub profile_id: String,
    pub group_key: String,
    pub path: String,
    pub added_at: Option<Millis>,
}

pub fn load_shared_folders(dir: &DataDir) -> Vec<SharedFolder> {
    let Some(doc) = usable(read_versioned(
        dir,
        SHARED_FOLDERS,
        "version",
        SHARED_FOLDERS_VERSION,
    )) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for (profile, groups) in doc
        .get("folders")
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
    {
        for (group, folder) in groups.as_object().into_iter().flatten() {
            if let Some(path) = folder.get("path").and_then(Value::as_str) {
                out.push(SharedFolder {
                    profile_id: profile.clone(),
                    group_key: group.clone(),
                    path: path.to_owned(),
                    added_at: folder.get("addedAt").and_then(json::as_millis),
                });
            }
        }
    }
    out
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PinBackup {
    #[serde(deserialize_with = "json::millis")]
    pub at: Millis,
    #[serde(default, deserialize_with = "json::lenient")]
    pub dropped: IndexMap<String, u64>,
    #[serde(default, deserialize_with = "json::lenient")]
    pub pins: IndexMap<String, ParkedPins>,
}

fn pin_backups_in_file(dir: &DataDir, name: &str) -> Vec<PinBackup> {
    usable(read_versioned(dir, name, "version", PINS_BACKUP_VERSION))
        .and_then(|doc| doc.get("backups").cloned())
        .and_then(|v| v.as_array().cloned())
        .map(|rows| {
            rows.iter()
                .filter_map(|row| PinBackup::deserialize(row).ok())
                .collect()
        })
        .unwrap_or_default()
}

pub fn load_pin_backups(dir: &DataDir) -> Vec<PinBackup> {
    let mut backups = pin_backups_in_file(dir, PINS_BACKUP);
    let mut beside: Vec<String> = dir
        .list("pins-backup-")
        .into_iter()
        .filter(|name| name.ends_with(".json"))
        .collect();
    beside.sort();
    for name in beside {
        backups.extend(pin_backups_in_file(dir, &name));
    }
    backups.sort_by_key(|backup| backup.at);
    backups
}

pub fn append_pin_backup(dir: &DataDir, backup: PinBackup) -> Result<bool, PersistError> {
    let mut backups = pin_backups_in_file(dir, PINS_BACKUP);
    backups.push(backup);
    let over = backups.len().saturating_sub(MAX_PIN_BACKUPS);
    backups.drain(..over);
    write_versioned(
        dir,
        PINS_BACKUP,
        "version",
        PINS_BACKUP_VERSION,
        serde_json::json!({ "backups": backups }),
    )
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ConfigFile {
    pub theme: Option<String>,
    pub settings: SettingsPatch,
    pub rejected: Vec<String>,
}

pub fn load_config(dir: &DataDir, platform: Platform) -> Option<ConfigFile> {
    let config = DataDir::new(dir.config_dir());
    let value = config.read_json(CONFIG, Limits::CONFIG).ok()??;
    let mut out = ConfigFile {
        theme: value
            .get("theme")
            .and_then(Value::as_str)
            .map(str::to_owned),
        ..ConfigFile::default()
    };
    for (key, raw) in value
        .get("settings")
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
    {
        let allowed = crate::settings::Settings::info(key).is_some_and(|info| info.config_file);
        if !allowed {
            out.rejected.push(key.clone());
            continue;
        }
        let value = if key == "shortcuts" {
            shortcuts_from_config(raw, platform)
        } else {
            Some(raw.clone())
        };
        match value {
            Some(value) => out.settings.0.push((key.clone(), value)),
            None => out.rejected.push(key.clone()),
        }
    }
    Some(out)
}

fn shortcuts_from_config(raw: &Value, platform: Platform) -> Option<Value> {
    let fields = raw.as_object()?;
    let mut out = Fields::new();
    for (id, combo) in fields {
        let stored = match combo {
            Value::String(text) if text.trim().is_empty() => vec![String::new()],
            Value::String(text) => Shortcut::parse_combo(text, platform)?.to_stored(),
            Value::Array(parts) => parts
                .iter()
                .map(|p| p.as_str().map(str::to_owned))
                .collect::<Option<Vec<_>>>()?,
            _ => return None,
        };
        out.insert(id.clone(), serde_json::to_value(stored).ok()?);
    }
    Some(Value::Object(out))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn dir() -> (tempfile::TempDir, DataDir) {
        let temp = tempfile::tempdir().unwrap();
        let data = DataDir::new(temp.path());
        (temp, data)
    }

    #[test]
    fn newer_documents_are_never_overwritten() {
        let (_t, data) = dir();
        data.write_atomic(
            air_traffic::DOCUMENT,
            br#"{"version": 99, "rules": [{"future": true}]}"#,
        )
        .unwrap();
        assert_eq!(load_air_traffic(&data), AirTrafficConfig::default());
        assert!(!save_air_traffic(&data, &AirTrafficConfig::default()).unwrap());
        assert!(
            String::from_utf8(data.read(air_traffic::DOCUMENT, 1000).unwrap().unwrap())
                .unwrap()
                .contains("future")
        );
    }

    #[test]
    fn downloads_round_trip_and_unfinished_ones_fail() {
        let (_t, data) = dir();
        data.write_atomic(DOWNLOADS, br#"{"version": 2, "downloads": [{"id": "a", "state": "downloading", "url": "https://x/a", "stagingId": "s", "destination": "/tmp/x"}, {"id": 4}, {"id": "b", "state": "finished", "url": "https://x/b", "offTheRecord": true}]}"#).unwrap();
        let (list, refused) = load_downloads(&data);
        assert!(refused, "the row without a usable id was refused");
        assert_eq!(list.len(), 1);
        assert_eq!(
            list.items()[0].state,
            crate::downloads::DownloadState::Failed
        );
        assert!(!list.items()[0].extra.contains_key("stagingId"));
        assert!(save_downloads(&data, &list).unwrap().is_some());
        let saved = data
            .read_json(DOWNLOADS, Limits::DOCUMENT)
            .unwrap()
            .unwrap();
        assert_eq!(saved["version"], json!(3));
        assert_eq!(load_downloads(&data).0.len(), 1);
    }

    #[test]
    fn engine_history_marks_round_trip_and_older_lists_count_as_legacy() {
        let (_t, data) = dir();
        assert!(
            !load_downloads(&data).0.engine_history_legacy(),
            "no list: the whole history comes"
        );
        data.write_atomic(DOWNLOADS, br#"{"version": 3, "downloads": []}"#)
            .unwrap();
        let (mut list, _) = load_downloads(&data);
        assert!(
            list.engine_history_legacy(),
            "a list saved before marks existed"
        );
        list.note_engine_listed("/p/Chromium/Default", 12.5);
        save_downloads(&data, &list).unwrap();
        let saved = data
            .read_json(DOWNLOADS, Limits::DOCUMENT)
            .unwrap()
            .unwrap();
        assert_eq!(
            (&saved["engineListed"], &saved["engineHistoryLegacy"]),
            (&json!({ "Default": 12.5 }), &json!(true))
        );
        save_downloads(&data, &crate::downloads::DownloadList::default()).unwrap();
        let (fresh, _) = load_downloads(&data);
        assert!(!fresh.engine_history_legacy() && fresh.engine_listed().is_empty());
        let mut pending = crate::downloads::DownloadList::default();
        pending
            .engine_removals
            .insert("g".into(), "/p/Chromium/Work".into());
        save_downloads(&data, &pending).unwrap();
        let saved = data
            .read_json(DOWNLOADS, Limits::DOCUMENT)
            .unwrap()
            .unwrap();
        assert_eq!(saved["engineRemovals"], json!({ "g": "/p/Chromium/Work" }));
        assert_eq!(
            load_downloads(&data).0.engine_removals(),
            &pending.engine_removals
        );
    }

    #[test]
    fn downloads_in_the_wrong_shape_count_as_refused() {
        let (_t, data) = dir();
        for shape in [
            br#"{"version": 3, "downloads": {"a": {"id": "a", "state": "finished"}}}"#.as_slice(),
            br#"{"version": 3, "downloads": "garbage"}"#,
            br#"{"version": 3}"#,
        ] {
            data.write_atomic(DOWNLOADS, shape).unwrap();
            let (list, refused) = load_downloads(&data);
            assert!(
                list.is_empty() && refused,
                "{}",
                String::from_utf8_lossy(shape)
            );
        }
        data.remove(DOWNLOADS).unwrap();
        assert!(
            !load_downloads(&data).1,
            "no document means nothing to keep"
        );
    }

    #[test]
    fn unreadable_documents_are_kept_aside_before_they_are_replaced() {
        let (_t, data) = dir();
        data.write_atomic(DOWNLOADS, br#"{"version": 3, "downloads": [{"id": "a""#)
            .unwrap();
        let (list, refused) = load_downloads(&data);
        assert!(list.is_empty() && !refused);
        assert!(save_downloads(&data, &list).unwrap().is_some());
        let asides = data.list("downloads-unreadable-");
        assert_eq!(asides.len(), 1);
        assert_eq!(
            data.read(&asides[0], 100).unwrap().unwrap(),
            br#"{"version": 3, "downloads": [{"id": "a""#
        );
        assert!(save_downloads(&data, &list).unwrap().is_some());
        assert_eq!(
            data.list("downloads-unreadable-").len(),
            1,
            "a good document is not copied again"
        );
    }

    #[test]
    fn sync_documents_use_their_short_version_field() {
        let (_t, data) = dir();
        assert!(!load_sync(&data).enabled);
        let doc = SyncDoc {
            enabled: true,
            folder: Some("/tmp/sync".into()),
            ..SyncDoc::default()
        };
        assert!(save_sync(&data, &doc).unwrap());
        let raw = data
            .read_json(sync::DOCUMENT, Limits::DOCUMENT)
            .unwrap()
            .unwrap();
        assert_eq!(raw["v"], json!(1));
        assert!(raw.get("version").is_none());
        assert_eq!(load_sync(&data), doc);
    }

    #[test]
    fn config_files_take_allowlisted_settings_and_combo_shortcuts() {
        let (_t, data) = dir();
        std::fs::create_dir_all(data.config_dir()).unwrap();
        std::fs::write(data.config_dir().join(CONFIG), r#"{"theme": "nord", "settings": {"tabLayout": "top", "cliControl": true, "shortcuts": {"newTab": "cmd+shift+n", "reopenClosedTab": ""}}}"#).unwrap();
        let config = load_config(&data, Platform::Mac).unwrap();
        assert_eq!(config.theme.as_deref(), Some("nord"));
        assert_eq!(config.rejected, vec!["cliControl"]);
        assert_eq!(config.settings.get("tabLayout"), Some(&json!("top")));
        assert_eq!(
            config.settings.get("shortcuts"),
            Some(&json!({"newTab": ["n", "shift", "command"], "reopenClosedTab": [""]}))
        );
        assert_eq!(
            load_config(&DataDir::new(data.root().join("nope")), Platform::Mac),
            None
        );
    }

    #[test]
    fn small_documents_tolerate_garbage() {
        let (_t, data) = dir();
        for name in [
            LINK_SOURCES,
            BOOKMARKS_CACHE,
            SHARED_FOLDERS,
            PINS_BACKUP,
            ONBOARDING,
        ] {
            data.write_atomic(name, b"[1, 2, 3]").unwrap();
        }
        assert!(load_recent_apps(&data).is_empty());
        assert!(load_bookmarks(&data, 0).is_empty());
        assert!(load_shared_folders(&data).is_empty());
        assert!(load_pin_backups(&data).is_empty());
        assert_eq!(load_onboarding(&data), None);
        data.write_atomic(LINK_SOURCES, br#"{"version": 1, "apps": [{"bundleId": "com.a", "name": "A"}, {"bundleId": "COM.A", "name": "A2"}, {"name": " "}]}"#).unwrap();
        assert_eq!(load_recent_apps(&data).len(), 1);
        for i in 0..25 {
            append_pin_backup(
                &data,
                PinBackup {
                    at: i,
                    dropped: IndexMap::new(),
                    pins: IndexMap::new(),
                },
            )
            .unwrap();
        }
        let backups = load_pin_backups(&data);
        assert_eq!((backups.len(), backups[0].at), (MAX_PIN_BACKUPS, 5));
    }

    #[test]
    fn streaming_version_probe_handles_edge_cases() {
        let (_t, data) = dir();
        assert!(matches!(
            check_versioned(&data, BOOKMARKS_CACHE, "version", BOOKMARKS_CACHE_VERSION),
            VersionCheck::Missing
        ));

        data.write_atomic(
            BOOKMARKS_CACHE,
            br#"{"trees":{},"version":1,"\u0076ersion":99}"#,
        )
        .unwrap();
        assert!(matches!(
            check_versioned(&data, BOOKMARKS_CACHE, "version", BOOKMARKS_CACHE_VERSION),
            VersionCheck::Newer
        ));
        assert!(
            !write_versioned(
                &data,
                BOOKMARKS_CACHE,
                "version",
                BOOKMARKS_CACHE_VERSION,
                json!({"trees": {}}),
            )
            .unwrap()
        );

        data.write_atomic(BOOKMARKS_CACHE, br#"{"version":99,"version":1,"trees":{}}"#)
            .unwrap();
        assert!(matches!(
            check_versioned(&data, BOOKMARKS_CACHE, "version", BOOKMARKS_CACHE_VERSION),
            VersionCheck::Usable
        ));

        data.write_atomic(BOOKMARKS_CACHE, br#"{"trees":{}}"#)
            .unwrap();
        assert!(matches!(
            check_versioned(&data, BOOKMARKS_CACHE, "version", BOOKMARKS_CACHE_VERSION),
            VersionCheck::Usable
        ));

        for bad in [
            b"[1, 2, 3]".as_slice(),
            br#"{"version":1,"trees":{}} trailing"#.as_slice(),
            br#"{"version":1,"trees":{"#.as_slice(),
            br#"{"version":"bad","trees":{}}"#.as_slice(),
        ] {
            data.write_atomic(BOOKMARKS_CACHE, bad).unwrap();
            assert!(matches!(
                check_versioned(&data, BOOKMARKS_CACHE, "version", BOOKMARKS_CACHE_VERSION),
                VersionCheck::Unusable
            ));
        }

        data.write_atomic(BOOKMARKS_CACHE, br#"{"version": 1, "trees": {"#)
            .unwrap();
        assert!(
            write_versioned(
                &data,
                BOOKMARKS_CACHE,
                "version",
                BOOKMARKS_CACHE_VERSION,
                json!({"trees": {}}),
            )
            .unwrap()
        );
        assert_eq!(data.list("bookmarks-cache-unreadable-").len(), 1);
    }
}
