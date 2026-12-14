use rusqlite::{Connection, Row, Transaction, params};

use ardia_omnibox::safety::{UrlKind, UrlSource, clean_title, validate_external_url};

use crate::error::{StoreError, StoreResult};
use crate::history::keeps_url;

pub const MOST_READING_ITEMS: u32 = 5000;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReadingItem {
    pub url: String,
    pub title: String,
    pub added_ms: i64,
    pub read_ms: Option<i64>,
}

const COLUMNS: &str = "url, title, added_ms, read_ms";

fn from_row(row: &Row<'_>) -> rusqlite::Result<ReadingItem> {
    Ok(ReadingItem {
        url: row.get(0)?,
        title: row.get(1)?,
        added_ms: row.get(2)?,
        read_ms: row.get(3)?,
    })
}

fn web_url(url: &str) -> Option<String> {
    validate_external_url(url, UrlSource::Page)
        .ok()
        .filter(|validated| validated.kind == UrlKind::Web && keeps_url(&validated.url))
        .map(|validated| validated.url)
}

fn checked_url(url: &str) -> StoreResult<String> {
    web_url(url).ok_or(StoreError::Invalid("reading list url"))
}

pub fn add(tx: &Transaction<'_>, url: &str, title: &str, now: i64) -> StoreResult<ReadingItem> {
    let item = ReadingItem {
        url: checked_url(url)?,
        title: clean_title(title),
        added_ms: now,
        read_ms: None,
    };
    tx.prepare_cached(
        "INSERT INTO reading_list (url, title, added_ms, read_ms) VALUES (?1, ?2, ?3, NULL) \
         ON CONFLICT(url) DO UPDATE SET title = excluded.title, added_ms = excluded.added_ms, \
         read_ms = NULL",
    )?
    .execute(params![item.url, item.title, item.added_ms])?;
    tx.prepare_cached(
        "DELETE FROM reading_list WHERE url != ?1 AND url NOT IN \
         (SELECT url FROM reading_list WHERE url != ?1 ORDER BY added_ms DESC, url DESC LIMIT ?2)",
    )?
    .execute(params![item.url, MOST_READING_ITEMS.saturating_sub(1)])?;
    Ok(item)
}

pub fn list(conn: &Connection, unread_only: bool, limit: u32) -> StoreResult<Vec<ReadingItem>> {
    let filter = if unread_only {
        "WHERE read_ms IS NULL "
    } else {
        ""
    };
    let mut statement = conn.prepare_cached(&format!(
        "SELECT {COLUMNS} FROM reading_list {filter}ORDER BY added_ms DESC, url DESC LIMIT ?1"
    ))?;
    let rows = statement.query_map(params![limit.min(MOST_READING_ITEMS)], from_row)?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

pub fn mark_read(tx: &Transaction<'_>, url: &str, read: bool, now: i64) -> StoreResult<bool> {
    let read_ms = read.then_some(now);
    let changed = tx
        .prepare_cached("UPDATE reading_list SET read_ms = ?2 WHERE url = ?1")?
        .execute(params![checked_url(url)?, read_ms])?;
    Ok(changed > 0)
}

pub fn remove(tx: &Transaction<'_>, urls: &[String]) -> StoreResult<u64> {
    let mut removed = 0u64;
    for url in urls.iter().filter_map(|url| web_url(url)) {
        let changed = tx
            .prepare_cached("DELETE FROM reading_list WHERE url = ?1")?
            .execute(params![url])?;
        removed = removed.saturating_add(u64::try_from(changed).unwrap_or(0));
    }
    Ok(removed)
}

#[cfg(test)]
mod tests {
    use rusqlite::Connection;

    use super::*;
    use crate::schema;

    fn database() -> Connection {
        let mut conn = Connection::open_in_memory().unwrap();
        schema::migrate(&mut conn).unwrap();
        conn
    }

    #[test]
    fn urls_are_validated_and_stored_normalized() {
        let mut conn = database();
        let tx = conn.transaction().unwrap();
        let item = add(&tx, "https://Me:secret@Read.EXAMPLE/post", "Post", 1).unwrap();
        assert_eq!(item.url, "https://read.example/post");
        for bad in [
            "https://",
            "javascript:alert(1)",
            "about:blank",
            "mailto:a@b.example",
            "ardia://settings",
            "",
        ] {
            assert!(add(&tx, bad, "x", 2).is_err(), "{bad:?}");
        }
        assert!(mark_read(&tx, "https://READ.example/post", true, 3).unwrap());
        assert!(mark_read(&tx, "https://", true, 3).is_err());
        assert_eq!(
            remove(
                &tx,
                &["https://".into(), "https://a:b@read.example/post".into()]
            )
            .unwrap(),
            1
        );
    }

    #[test]
    fn a_backward_clock_never_evicts_the_page_just_saved() {
        let mut conn = database();
        let tx = conn.transaction().unwrap();
        for index in 0..MOST_READING_ITEMS {
            tx.execute(
                "INSERT INTO reading_list (url, title, added_ms, read_ms) VALUES (?1, '', ?2, NULL)",
                params![
                    format!("https://old.example/{index}"),
                    1000 + i64::from(index)
                ],
            )
            .unwrap();
        }
        let saved = add(&tx, "https://new.example/", "New", 0).unwrap();
        let count: u32 = tx
            .query_row("SELECT count(*) FROM reading_list", [], |row| row.get(0))
            .unwrap();
        assert_eq!(count, MOST_READING_ITEMS);
        let kept: bool = tx
            .query_row(
                "SELECT EXISTS (SELECT 1 FROM reading_list WHERE url = ?1)",
                params![saved.url],
                |row| row.get(0),
            )
            .unwrap();
        assert!(kept);
        let oldest_kept: bool = tx
            .query_row(
                "SELECT EXISTS (SELECT 1 FROM reading_list WHERE url = 'https://old.example/0')",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert!(!oldest_kept);
    }
}
