use std::path::Path;

use crate::chromium_search_engine::{ImportedSearchEngine, engine};

pub(crate) fn keyword(guid: &str, web_data: &Path) -> Option<ImportedSearchEngine> {
    if std::fs::symlink_metadata(web_data).is_err() {
        return None;
    }
    let db = crate::sqlite::Snapshot::copying(web_data).ok()?;
    if !db.table_exists("keywords") {
        return None;
    }
    let mut found = None;
    let _ = db.query(
        &format!(
            "SELECT * FROM keywords WHERE sync_guid = '{}' LIMIT 1",
            guid.replace('\'', "''")
        ),
        |row| {
            found = engine(
                row.text("short_name").as_deref(),
                row.text("keyword").as_deref(),
                row.text("url").as_deref(),
                row.int("prepopulate_id"),
            );
            false
        },
    );
    found
}

#[cfg(test)]
#[test]
fn profiles_bring_the_engine_they_search_with() {
    use crate::chromium_search_engine::read;
    use crate::chromium_search_engine::tests::{docs, duckduckgo};

    let support = crate::fixture("home/Library/Application Support");
    assert_eq!(
        read(&support.join("Arc/User Data/Default")),
        Some(duckduckgo())
    );
    assert_eq!(read(&support.join("Arc/User Data/Profile 1")), None);
    let chrome = read(&support.join("Google/Chrome/Default")).unwrap();
    assert_eq!(chrome.url, docs().url);
    assert_eq!(chrome.prepopulate_id, None);
    let dir = tempfile::tempdir().unwrap();
    assert_eq!(read(dir.path()), None);
    std::fs::write(dir.path().join("Preferences"), "{not json").unwrap();
    assert_eq!(read(dir.path()), None);
}
