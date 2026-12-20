use crate::error::Result;
use crate::schema;
use rusqlite::{Connection, OpenFlags, OptionalExtension, TransactionBehavior, params};
use std::path::Path;

pub const HALF_LIFE_MS: f64 = 30.0 * 24.0 * 60.0 * 60.0 * 1000.0;
const MAX_TERMS: usize = 8;

const SCHEMA: &str = r#"
CREATE TABLE IF NOT EXISTS search_entries (
    id INTEGER PRIMARY KEY,
    url TEXT NOT NULL UNIQUE,
    title TEXT NOT NULL,
    visits INTEGER NOT NULL,
    last_visit_ms INTEGER NOT NULL,
    frecency REAL NOT NULL,
    open_tab TEXT
);
CREATE VIRTUAL TABLE IF NOT EXISTS search_fts USING fts5(
    title,
    url,
    content = 'search_entries',
    content_rowid = 'id',
    tokenize = 'unicode61 remove_diacritics 2',
    prefix = '1 2 3'
);
CREATE TRIGGER IF NOT EXISTS search_entries_ai AFTER INSERT ON search_entries BEGIN
    INSERT INTO search_fts (rowid, title, url) VALUES (new.id, new.title, new.url);
END;
CREATE TRIGGER IF NOT EXISTS search_entries_ad AFTER DELETE ON search_entries BEGIN
    INSERT INTO search_fts (search_fts, rowid, title, url) VALUES ('delete', old.id, old.title, old.url);
END;
CREATE TRIGGER IF NOT EXISTS search_entries_au AFTER UPDATE OF title, url ON search_entries BEGIN
    INSERT INTO search_fts (search_fts, rowid, title, url) VALUES ('delete', old.id, old.title, old.url);
    INSERT INTO search_fts (rowid, title, url) VALUES (new.id, new.title, new.url);
END;
"#;

#[derive(Clone, Debug, PartialEq)]
pub struct Visit<'a> {
    pub url: &'a str,
    pub title: &'a str,
    pub at_ms: i64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SearchHit {
    pub url: String,
    pub title: String,
    pub visits: i64,
    pub last_visit_ms: i64,
    pub open_tab: Option<String>,
}

pub struct SearchIndex {
    conn: Connection,
}

pub fn frecency(visits: i64, last_visit_ms: i64) -> f64 {
    let visits = visits.max(1) as f64;
    visits.ln() + (last_visit_ms as f64 / HALF_LIFE_MS) * std::f64::consts::LN_2
}

fn combining_mark(c: char) -> bool {
    matches!(
        u32::from(c),
        0x0300..=0x036F | 0x1AB0..=0x1AFF | 0x1DC0..=0x1DFF | 0x20D0..=0x20FF | 0xFE20..=0xFE2F
    )
}

pub fn match_expression(query: &str) -> Option<String> {
    let terms: Vec<String> = query
        .split(|c: char| !(c.is_alphanumeric() || combining_mark(c)))
        .filter(|term| !term.is_empty())
        .take(MAX_TERMS)
        .map(|term| format!("\"{}\"*", term.to_lowercase()))
        .collect();
    (!terms.is_empty()).then(|| terms.join(" "))
}

impl SearchIndex {
    pub fn open(path: &Path) -> Result<SearchIndex> {
        let flags = OpenFlags::SQLITE_OPEN_READ_WRITE
            | OpenFlags::SQLITE_OPEN_CREATE
            | OpenFlags::SQLITE_OPEN_NO_MUTEX;
        let conn = Connection::open_with_flags(path, flags)?;
        schema::configure(&conn)?;
        conn.execute_batch(SCHEMA)?;
        Ok(SearchIndex { conn })
    }

    pub fn record_visits(&mut self, visits: &[Visit<'_>]) -> Result<()> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        {
            let mut seen = tx.prepare_cached(
                "SELECT visits, last_visit_ms FROM search_entries WHERE url = ?1",
            )?;
            let mut update = tx.prepare_cached(
                "UPDATE search_entries SET
                     title = CASE WHEN ?2 = '' OR NOT ?6 THEN title ELSE ?2 END,
                     visits = ?3, last_visit_ms = ?4, frecency = ?5
                 WHERE url = ?1",
            )?;
            let mut insert = tx.prepare_cached(
                "INSERT INTO search_entries (url, title, visits, last_visit_ms, frecency)
                 VALUES (?1, ?2, 1, ?3, ?4)",
            )?;
            for visit in visits {
                let existing = seen
                    .query_row([visit.url], |row| {
                        Ok((row.get::<_, i64>(0)?, row.get::<_, i64>(1)?))
                    })
                    .optional()?;
                match existing {
                    Some((count, seen)) => {
                        let count = count.saturating_add(1);
                        let newest = visit.at_ms >= seen;
                        let last = seen.max(visit.at_ms);
                        update.execute(params![
                            visit.url,
                            visit.title,
                            count,
                            last,
                            frecency(count, last),
                            newest
                        ])?;
                    }
                    None => {
                        insert.execute(params![
                            visit.url,
                            visit.title,
                            visit.at_ms,
                            frecency(1, visit.at_ms)
                        ])?;
                    }
                }
            }
        }
        tx.commit()?;
        Ok(())
    }

    pub fn set_open_tab(&mut self, url: &str, tab: Option<&str>) -> Result<usize> {
        Ok(self.conn.execute(
            "UPDATE search_entries SET open_tab = ?2 WHERE url = ?1",
            params![url, tab],
        )?)
    }

    pub fn forget(&mut self, url: &str) -> Result<usize> {
        Ok(self
            .conn
            .execute("DELETE FROM search_entries WHERE url = ?1", [url])?)
    }

    pub fn len(&self) -> Result<usize> {
        let count: i64 = self
            .conn
            .query_row("SELECT COUNT(*) FROM search_entries", [], |row| row.get(0))?;
        Ok(usize::try_from(count).unwrap_or(0))
    }

    pub fn is_empty(&self) -> Result<bool> {
        Ok(self.len()? == 0)
    }

    pub fn query(&self, text: &str, limit: usize) -> Result<Vec<SearchHit>> {
        let Some(expression) = match_expression(text) else {
            return Ok(Vec::new());
        };
        let mut stmt = self.conn.prepare_cached(
            "SELECT e.url, e.title, e.visits, e.last_visit_ms, e.open_tab
             FROM search_fts
             JOIN search_entries e ON e.id = search_fts.rowid
             WHERE search_fts MATCH ?1
             ORDER BY e.frecency DESC, e.id
             LIMIT ?2",
        )?;
        let hits = stmt
            .query_map(
                params![expression, i64::try_from(limit).unwrap_or(i64::MAX)],
                |row| {
                    Ok(SearchHit {
                        url: row.get(0)?,
                        title: row.get(1)?,
                        visits: row.get(2)?,
                        last_visit_ms: row.get(3)?,
                        open_tab: row.get(4)?,
                    })
                },
            )?
            .collect::<std::result::Result<_, _>>()?;
        Ok(hits)
    }
}
