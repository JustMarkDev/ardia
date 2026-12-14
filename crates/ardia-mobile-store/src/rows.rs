use rusqlite::{Connection, OptionalExtension, Row, Transaction, params};

use ardia_omnibox::safety::{LONGEST_TITLE, clamp_text};

use crate::error::StoreResult;
use crate::tabs::{Tab, TabOrigin};

pub const TAB_COLUMNS: &str = "id, url, title, created_ms, last_active_ms, archived_at_ms, position, \
    space_id, favicon_url, theme_color, snapshot_file, origin, received_key, received_from_device, pinned_key";

pub const ID_CHUNK: usize = 500;

pub fn tab_from_row(row: &Row<'_>) -> rusqlite::Result<Tab> {
    let position: f64 = row.get(6)?;
    Ok(Tab {
        id: row.get(0)?,
        url: row.get(1)?,
        title: row.get(2)?,
        created_ms: row.get(3)?,
        last_active_ms: row.get(4)?,
        archived_at_ms: row.get(5)?,
        position: if position.is_finite() { position } else { 0.0 },
        space_id: row.get(7)?,
        favicon_url: row.get(8)?,
        theme_color: row.get(9)?,
        snapshot_file: row.get(10)?,
        origin: TabOrigin::from_key(&row.get::<_, String>(11)?),
        received_key: row.get(12)?,
        received_from_device: row.get(13)?,
        pinned_key: row.get(14)?,
        is_private: false,
    })
}

pub fn put_tab(tx: &Transaction<'_>, tab: &Tab) -> StoreResult<()> {
    if tab.is_private {
        return Ok(());
    }
    tx.prepare_cached(&format!(
        "INSERT INTO tabs ({TAB_COLUMNS}) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15) \
         ON CONFLICT(id) DO UPDATE SET url = excluded.url, title = excluded.title, created_ms = excluded.created_ms, \
         last_active_ms = excluded.last_active_ms, archived_at_ms = excluded.archived_at_ms, position = excluded.position, \
         space_id = excluded.space_id, favicon_url = excluded.favicon_url, theme_color = excluded.theme_color, \
         snapshot_file = excluded.snapshot_file, origin = excluded.origin, received_key = excluded.received_key, \
         received_from_device = excluded.received_from_device, pinned_key = excluded.pinned_key"
    ))?
    .execute(params![
        tab.id,
        tab.url,
        clamp_text(&tab.title, LONGEST_TITLE),
        tab.created_ms,
        tab.last_active_ms,
        tab.archived_at_ms,
        if tab.position.is_finite() { tab.position } else { 0.0 },
        tab.space_id,
        tab.favicon_url,
        tab.theme_color,
        tab.snapshot_file,
        tab.origin.key(),
        tab.received_key,
        tab.received_from_device,
        tab.pinned_key,
    ])?;
    Ok(())
}

pub fn remove_tab(tx: &Transaction<'_>, id: &str) -> StoreResult<()> {
    tx.prepare_cached("DELETE FROM tabs WHERE id = ?1")?
        .execute(params![id])?;
    Ok(())
}

pub fn clear_archived(tx: &Transaction<'_>, keep: &[String]) -> StoreResult<()> {
    if keep.is_empty() {
        tx.execute("DELETE FROM tabs WHERE archived_at_ms IS NOT NULL", [])?;
        return Ok(());
    }
    tx.execute(
        "CREATE TEMP TABLE IF NOT EXISTS kept_ids (id TEXT PRIMARY KEY)",
        [],
    )?;
    tx.execute("DELETE FROM temp.kept_ids", [])?;
    for id in keep {
        tx.prepare_cached("INSERT OR IGNORE INTO temp.kept_ids (id) VALUES (?1)")?
            .execute(params![id])?;
    }
    tx.execute(
        "DELETE FROM tabs WHERE archived_at_ms IS NOT NULL AND id NOT IN (SELECT id FROM temp.kept_ids)",
        [],
    )?;
    tx.execute("DELETE FROM temp.kept_ids", [])?;
    Ok(())
}

pub fn open_tabs(conn: &Connection) -> StoreResult<Vec<Tab>> {
    let mut statement = conn.prepare(&format!(
        "SELECT {TAB_COLUMNS} FROM tabs WHERE archived_at_ms IS NULL ORDER BY position"
    ))?;
    let rows = statement.query_map([], tab_from_row)?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

pub fn archived_count(conn: &Connection) -> StoreResult<u64> {
    let count: i64 = conn.query_row(
        "SELECT count(*) FROM tabs WHERE archived_at_ms IS NOT NULL",
        [],
        |row| row.get(0),
    )?;
    Ok(u64::try_from(count).unwrap_or(0))
}

pub fn archived_tab(conn: &Connection, id: &str) -> StoreResult<Option<Tab>> {
    Ok(conn
        .query_row(
            &format!("SELECT {TAB_COLUMNS} FROM tabs WHERE id = ?1 AND archived_at_ms IS NOT NULL"),
            params![id],
            tab_from_row,
        )
        .optional()?)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ArchiveCursor {
    pub archived_at_ms: i64,
    pub id: String,
}

#[derive(Clone, Copy, Debug)]
pub struct SpaceFilter<'a> {
    pub id: &'a str,
    pub unassigned: Option<&'a [String]>,
}

pub fn archive_page(
    conn: &Connection,
    before: Option<&ArchiveCursor>,
    words: &[String],
    space: Option<&SpaceFilter<'_>>,
    limit: u32,
) -> StoreResult<Vec<Tab>> {
    let mut sql = format!("SELECT {TAB_COLUMNS} FROM tabs WHERE archived_at_ms IS NOT NULL");
    let mut values: Vec<rusqlite::types::Value> = Vec::new();
    if let Some(space) = space {
        values.push(space.id.to_owned().into());
        match space.unassigned {
            None => sql.push_str(" AND space_id = ?"),
            Some(known) => {
                sql.push_str(" AND (space_id = ? OR space_id IS NULL");
                if !known.is_empty() {
                    let marks = vec!["?"; known.len()].join(",");
                    sql.push_str(" OR space_id NOT IN (");
                    sql.push_str(&marks);
                    sql.push(')');
                    values.extend(known.iter().map(|id| id.clone().into()));
                }
                sql.push(')');
            }
        }
    }
    if let Some(cursor) = before {
        sql.push_str(" AND (archived_at_ms < ? OR (archived_at_ms = ? AND id < ?))");
        values.push(cursor.archived_at_ms.into());
        values.push(cursor.archived_at_ms.into());
        values.push(cursor.id.clone().into());
    }
    for word in words.iter().take(8) {
        let pattern = like_pattern(word);
        sql.push_str(" AND (title LIKE ? ESCAPE '\\' OR url LIKE ? ESCAPE '\\')");
        values.push(pattern.clone().into());
        values.push(pattern.into());
    }
    sql.push_str(" ORDER BY archived_at_ms DESC, id DESC LIMIT ?");
    values.push(i64::from(limit.min(1000)).into());
    let mut statement = conn.prepare_cached(&sql)?;
    let rows = statement.query_map(rusqlite::params_from_iter(values), tab_from_row)?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

pub fn expired_archived_ids(
    conn: &Connection,
    cutoff_ms: i64,
    keep: usize,
) -> StoreResult<Vec<String>> {
    let mut statement = conn.prepare(
        "SELECT id FROM tabs WHERE archived_at_ms IS NOT NULL AND archived_at_ms < ?1 \
         UNION SELECT id FROM (SELECT id FROM tabs WHERE archived_at_ms IS NOT NULL \
         ORDER BY archived_at_ms DESC, id DESC LIMIT -1 OFFSET ?2)",
    )?;
    let rows = statement.query_map(
        params![cutoff_ms, i64::try_from(keep).unwrap_or(i64::MAX)],
        |row| row.get(0),
    )?;
    Ok(rows.collect::<rusqlite::Result<Vec<String>>>()?)
}

pub fn received_receipts(conn: &Connection) -> StoreResult<std::collections::HashSet<String>> {
    let mut statement = conn.prepare("SELECT receipt FROM received_tabs")?;
    let rows = statement.query_map([], |row| row.get::<_, String>(0))?;
    Ok(rows.collect::<rusqlite::Result<std::collections::HashSet<_>>>()?)
}

pub fn known_received_keys(
    conn: &Connection,
    keys: &[String],
) -> StoreResult<std::collections::HashSet<String>> {
    let mut found = std::collections::HashSet::new();
    for chunk in keys.chunks(ID_CHUNK) {
        let marks = vec!["?"; chunk.len()].join(",");
        let mut statement = conn.prepare(&format!(
            "SELECT received_key FROM tabs WHERE received_key IN ({marks})"
        ))?;
        let rows = statement.query_map(rusqlite::params_from_iter(chunk.iter()), |row| {
            row.get::<_, String>(0)
        })?;
        for row in rows {
            found.insert(row?);
        }
    }
    Ok(found)
}

#[must_use]
pub fn like_pattern(text: &str) -> String {
    let escaped = text
        .replace('\\', "\\\\")
        .replace('%', "\\%")
        .replace('_', "\\_");
    format!("%{escaped}%")
}

pub fn save_state(tx: &Transaction<'_>, id: &str, data: Option<&[u8]>) -> StoreResult<()> {
    match data {
        Some(data) => tx
            .prepare_cached(
                "INSERT INTO tab_state (id, data) SELECT ?1, ?2 WHERE EXISTS (SELECT 1 FROM tabs WHERE id = ?1) \
                 ON CONFLICT(id) DO UPDATE SET data = excluded.data",
            )?
            .execute(params![id, data])?,
        None => tx
            .prepare_cached("DELETE FROM tab_state WHERE id = ?1")?
            .execute(params![id])?,
    };
    Ok(())
}

pub fn load_state(conn: &Connection, id: &str) -> StoreResult<Option<Vec<u8>>> {
    Ok(conn
        .query_row(
            "SELECT data FROM tab_state WHERE id = ?1",
            params![id],
            |row| row.get(0),
        )
        .optional()?)
}
