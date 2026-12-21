use super::{DOWNLOADS, DOWNLOADS_VERSION, read_versioned, usable, write_versioned_serializable};
use crate::downloads::{Download, DownloadList};
use crate::json;
use crate::persistence::{DataDir, PersistError};
use serde::Serialize;
use serde_json::Value;
use std::collections::BTreeMap;

const ROW_FIELDS: [&str; 17] = [
    "id",
    "url",
    "filename",
    "path",
    "state",
    "failureReason",
    "paused",
    "dangerous",
    "received",
    "total",
    "speed",
    "mimeType",
    "profile",
    "offTheRecord",
    "staging",
    "startTime",
    "file",
];

pub fn load_downloads(dir: &DataDir) -> (DownloadList, bool) {
    let found = usable(read_versioned(dir, DOWNLOADS, "version", DOWNLOADS_VERSION));
    let whole = found
        .as_ref()
        .is_none_or(|doc| doc.get("downloads").is_some_and(Value::is_array));
    let listed_marks = found.as_ref().and_then(|doc| doc.get(ENGINE_LISTED));
    let legacy = found.as_ref().is_some_and(|doc| {
        listed_marks.is_none() || doc.get(ENGINE_HISTORY_LEGACY) == Some(&Value::Bool(true))
    });
    let engine_listed: BTreeMap<String, f64> = listed_marks
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
        .filter_map(|(folder, through)| Some((folder.clone(), through.as_f64()?)))
        .filter(|(_, through)| through.is_finite())
        .collect();
    let engine_removals: BTreeMap<String, String> = found
        .as_ref()
        .and_then(|doc| doc.get(ENGINE_REMOVALS))
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
        .filter_map(|(id, profile)| Some((id.clone(), profile.as_str()?.to_owned())))
        .collect();
    let rows = found
        .and_then(|mut doc| doc.shift_remove("downloads"))
        .map(|rows| json::take_rows(Some(rows)))
        .unwrap_or_default();
    let listed = rows.len();
    let parsed: Vec<Download> = rows
        .into_iter()
        .filter(Download::row_is_valid)
        .filter_map(|row| serde_json::from_value::<Download>(row).ok())
        .map(|d| d.saved())
        .collect();
    let refused = !whole || parsed.len() < listed;
    let mut list = DownloadList::from_saved(parsed);
    list.engine_listed = engine_listed;
    list.engine_history_legacy = legacy;
    list.engine_removals = engine_removals;
    list.loaded_at = launched_at();
    (list, refused)
}

fn launched_at() -> Option<f64> {
    static LAUNCHED_AT: std::sync::OnceLock<Option<f64>> = std::sync::OnceLock::new();
    *LAUNCHED_AT.get_or_init(|| {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .ok()
            .map(|since| since.as_secs_f64() * 1000.0)
    })
}

const ENGINE_LISTED: &str = "engineListed";
const ENGINE_HISTORY_LEGACY: &str = "engineHistoryLegacy";
const ENGINE_REMOVALS: &str = "engineRemovals";

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct DownloadsDocument<'a> {
    downloads: SavedDownloads<'a>,
    engine_listed: &'a BTreeMap<String, f64>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    engine_history_legacy: bool,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    engine_removals: &'a BTreeMap<String, String>,
    version: u64,
}

struct SavedDownloads<'a>(&'a DownloadList);

impl Serialize for SavedDownloads<'_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_seq(
            self.0
                .items()
                .iter()
                .filter(|d| !d.is_private())
                .map(|d| SavedRow(d.saved())),
        )
    }
}

struct SavedRow(Download);

impl Serialize for SavedRow {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let repeats_a_field = self
            .0
            .extra
            .keys()
            .any(|key| ROW_FIELDS.contains(&key.as_str()));
        if repeats_a_field {
            serde_json::to_value(&self.0)
                .map_err(serde::ser::Error::custom)?
                .serialize(serializer)
        } else {
            self.0.serialize(serializer)
        }
    }
}

pub fn save_downloads(dir: &DataDir, list: &DownloadList) -> Result<Option<usize>, PersistError> {
    write_versioned_serializable(
        dir,
        DOWNLOADS,
        "version",
        DOWNLOADS_VERSION,
        &DownloadsDocument {
            downloads: SavedDownloads(list),
            engine_listed: list.engine_listed(),
            engine_history_legacy: list.engine_history_legacy(),
            engine_removals: list.engine_removals(),
            version: DOWNLOADS_VERSION,
        },
    )
}
