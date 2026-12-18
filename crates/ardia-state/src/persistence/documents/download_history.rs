use super::{DOWNLOADS, DOWNLOADS_VERSION, read_versioned, usable, write_versioned_serializable};
use crate::downloads::{Download, DownloadList};
use crate::json;
use crate::persistence::{DataDir, PersistError};
use serde::Serialize;
use serde_json::Value;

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
    (DownloadList::from_saved(parsed), refused)
}

#[derive(Serialize)]
struct DownloadsDocument<'a> {
    downloads: SavedDownloads<'a>,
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
            version: DOWNLOADS_VERSION,
        },
    )
}
