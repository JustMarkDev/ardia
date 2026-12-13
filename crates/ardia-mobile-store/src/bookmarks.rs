use rusqlite::{Connection, Row, Transaction, params};

use ardia_omnibox::safety::{LONGEST_TITLE, clamp_text, is_clean_id};

use crate::error::{StoreError, StoreResult};
use crate::history::keeps_url;
use crate::rows::like_pattern;

const MOST_BOOKMARKS_PER_SPACE: usize = 50_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum BookmarkKind {
    Folder,
    Bookmark,
}

impl BookmarkKind {
    #[must_use]
    pub const fn key(self) -> &'static str {
        match self {
            Self::Folder => "folder",
            Self::Bookmark => "bookmark",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Bookmark {
    pub id: String,
    pub parent_id: Option<String>,
    pub space_id: Option<String>,
    pub kind: BookmarkKind,
    pub title: String,
    pub url: Option<String>,
    pub position: f64,
    pub updated_ms: i64,
}

fn from_row(row: &Row<'_>) -> rusqlite::Result<Bookmark> {
    let kind: String = row.get(3)?;
    let position: f64 = row.get(6)?;
    Ok(Bookmark {
        id: row.get(0)?,
        parent_id: row.get(1)?,
        space_id: row.get(2)?,
        kind: if kind == "folder" {
            BookmarkKind::Folder
        } else {
            BookmarkKind::Bookmark
        },
        title: row.get(4)?,
        url: row.get(5)?,
        position: if position.is_finite() { position } else { 0.0 },
        updated_ms: row.get(7)?,
    })
}

const COLUMNS: &str = "id, parent_id, space_id, kind, title, url, position, updated_ms";

fn clean(bookmark: &Bookmark) -> Option<Bookmark> {
    if !is_clean_id(&bookmark.id)
        || bookmark
            .parent_id
            .as_deref()
            .is_some_and(|p| !is_clean_id(p) || p == bookmark.id)
    {
        return None;
    }
    let url = match bookmark.kind {
        BookmarkKind::Folder => None,
        BookmarkKind::Bookmark => Some(bookmark.url.clone().filter(|url| keeps_url(url))?),
    };
    Some(Bookmark {
        title: clamp_text(bookmark.title.trim(), LONGEST_TITLE),
        url,
        position: if bookmark.position.is_finite() {
            bookmark.position
        } else {
            0.0
        },
        ..bookmark.clone()
    })
}

pub fn replace_space(
    tx: &Transaction<'_>,
    space_id: Option<&str>,
    items: &[Bookmark],
) -> StoreResult<u64> {
    if items.len() > MOST_BOOKMARKS_PER_SPACE {
        return Err(StoreError::TooLarge {
            field: "bookmarks",
            limit: u64::try_from(MOST_BOOKMARKS_PER_SPACE).unwrap_or(u64::MAX),
        });
    }
    match space_id {
        Some(space) => tx.execute("DELETE FROM bookmarks WHERE space_id = ?1", params![space])?,
        None => tx.execute("DELETE FROM bookmarks WHERE space_id IS NULL", [])?,
    };
    tx.execute_batch("PRAGMA defer_foreign_keys = ON")?;
    let ids: std::collections::HashSet<&str> = items.iter().map(|b| b.id.as_str()).collect();
    let mut stored = 0u64;
    for item in items {
        let Some(mut bookmark) = clean(item) else {
            continue;
        };
        bookmark.space_id = space_id.map(str::to_owned);
        if bookmark
            .parent_id
            .as_deref()
            .is_some_and(|parent| !ids.contains(parent))
        {
            bookmark.parent_id = None;
        }
        tx.prepare_cached(&format!(
            "INSERT INTO bookmarks ({COLUMNS}) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8) \
             ON CONFLICT(id) DO UPDATE SET parent_id = excluded.parent_id, space_id = excluded.space_id, \
             kind = excluded.kind, title = excluded.title, url = excluded.url, position = excluded.position, \
             updated_ms = excluded.updated_ms"
        ))?
        .execute(params![
            bookmark.id,
            bookmark.parent_id,
            bookmark.space_id,
            bookmark.kind.key(),
            bookmark.title,
            bookmark.url,
            bookmark.position,
            bookmark.updated_ms,
        ])?;
        stored = stored.saturating_add(1);
    }
    tx.execute(
        "UPDATE bookmarks SET parent_id = NULL WHERE parent_id IS NOT NULL AND parent_id NOT IN (SELECT id FROM bookmarks)",
        [],
    )?;
    Ok(stored)
}

pub fn children(
    conn: &Connection,
    space_id: Option<&str>,
    parent_id: Option<&str>,
) -> StoreResult<Vec<Bookmark>> {
    let mut statement = conn.prepare_cached(&format!(
        "SELECT {COLUMNS} FROM bookmarks WHERE space_id IS ?1 AND parent_id IS ?2 ORDER BY position, id"
    ))?;
    let rows = statement.query_map(params![space_id, parent_id], from_row)?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

pub fn search(conn: &Connection, text: &str, limit: u32) -> StoreResult<Vec<Bookmark>> {
    let pattern = like_pattern(text.trim());
    let mut statement = conn.prepare_cached(&format!(
        "SELECT {COLUMNS} FROM bookmarks WHERE kind = 'bookmark' AND (title LIKE ?1 ESCAPE '\\' OR url LIKE ?1 ESCAPE '\\') \
         ORDER BY updated_ms DESC LIMIT ?2"
    ))?;
    let rows = statement.query_map(params![pattern, limit.min(1000)], from_row)?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

pub fn all_urls(conn: &Connection, limit: u32) -> StoreResult<Vec<(String, String)>> {
    let mut statement = conn.prepare_cached(
        "SELECT url, title FROM bookmarks WHERE kind = 'bookmark' AND url IS NOT NULL ORDER BY updated_ms DESC LIMIT ?1",
    )?;
    let rows = statement.query_map(params![limit], |row| Ok((row.get(0)?, row.get(1)?)))?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}
