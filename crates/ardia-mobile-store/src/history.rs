use std::collections::HashMap;

use rusqlite::{Connection, Row, Transaction, params};

use ardia_omnibox::safety::{LONGEST_TITLE, LONGEST_URL, clamp_text};

use crate::error::{StoreError, StoreResult};
use crate::rows::{ID_CHUNK, like_pattern};
use crate::tabs::is_syncable_url;

pub use ardia_browsing_core::history::{HISTORY_RETENTION_MS, day_start};

pub const SUMMARY_LIMIT: u32 = 5000;
const MOST_SEEKED_SUMMARY: u32 = 1024;
const LONGEST_PAGE: u32 = 1000;
const MOST_WORDS: usize = 8;
pub const MOST_DELETED_IDS: usize = 10_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Transition {
    Typed,
    Link,
    BackForward,
    FormSubmit,
    Restored,
    Other,
}

impl Transition {
    #[must_use]
    pub const fn key(self) -> &'static str {
        match self {
            Self::Typed => "typed",
            Self::Link => "link",
            Self::BackForward => "backForward",
            Self::FormSubmit => "formSubmit",
            Self::Restored => "restored",
            Self::Other => "other",
        }
    }

    #[must_use]
    pub fn from_key(key: &str) -> Self {
        match key {
            "typed" => Self::Typed,
            "link" => Self::Link,
            "backForward" => Self::BackForward,
            "formSubmit" => Self::FormSubmit,
            "restored" => Self::Restored,
            _ => Self::Other,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VisitInput {
    pub url: String,
    pub title: String,
    pub transition: Transition,
    pub space_id: Option<String>,
    pub visited_ms: i64,
    pub is_private: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Visit {
    pub id: i64,
    pub url: String,
    pub title: String,
    pub visited_ms: i64,
    pub space_id: Option<String>,
    pub transition: Transition,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HistoryRow {
    pub url: String,
    pub title: String,
    pub visits: u32,
    pub last_visit_ms: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HistoryDay {
    pub day_start_ms: i64,
    pub visits: Vec<Visit>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HistoryDays {
    pub days: Vec<HistoryDay>,
    pub next: Option<VisitCursor>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HistoryChange {
    Added { visit: Visit },
    Amended { visit: Visit, previous_url: String },
    RemovedVisits { ids: Vec<i64> },
    RemovedUrls { urls: Vec<String> },
    RemovedRange { from_ms: i64, to_ms: i64 },
    Reset,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VisitCursor {
    pub visited_ms: i64,
    pub id: i64,
}

pub(crate) fn stored_text(text: &str) -> &str {
    text.split('\0').next().unwrap_or_default()
}

pub(crate) fn stored_title(title: &str) -> String {
    clamp_text(stored_text(title), LONGEST_TITLE)
}

#[must_use]
pub fn keeps_url(url: &str) -> bool {
    is_syncable_url(url) && url.len() <= LONGEST_URL && !url.chars().any(char::is_control)
}

fn visit_from_row(row: &Row<'_>) -> rusqlite::Result<Visit> {
    Ok(Visit {
        id: row.get(0)?,
        url: row.get(1)?,
        title: row.get(2)?,
        visited_ms: row.get(3)?,
        space_id: row.get(4)?,
        transition: Transition::from_key(&row.get::<_, String>(5)?),
    })
}

const VISIT_COLUMNS: &str = "id, url, title, visited_ms, space_id, transition";

pub fn max_id(conn: &Connection) -> StoreResult<i64> {
    Ok(
        conn.query_row("SELECT coalesce(max(id), 0) FROM visits", [], |row| {
            row.get(0)
        })?,
    )
}

#[must_use]
pub fn build_visit(id: i64, visit: &VisitInput) -> Option<Visit> {
    if visit.is_private || !keeps_url(stored_text(&visit.url)) {
        return None;
    }
    Some(Visit {
        id,
        url: stored_text(&visit.url).to_owned(),
        title: stored_title(&visit.title),
        visited_ms: visit.visited_ms,
        space_id: visit.space_id.clone(),
        transition: visit.transition,
    })
}

pub fn insert_visit(tx: &Transaction<'_>, visit: &Visit) -> StoreResult<()> {
    tx.prepare_cached(
        "INSERT INTO visits (id, url, title, visited_ms, space_id, transition) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
    )?
    .execute(params![
        visit.id,
        visit.url,
        visit.title,
        visit.visited_ms,
        visit.space_id,
        visit.transition.key()
    ])?;
    Ok(())
}

pub fn update_visit(
    tx: &Transaction<'_>,
    id: i64,
    url: Option<&str>,
    title: Option<&str>,
) -> StoreResult<()> {
    let url = url.map(stored_text).filter(|url| keeps_url(url));
    let title = title.map(stored_title).filter(|t| !t.is_empty());
    if url.is_none() && title.is_none() {
        return Ok(());
    }
    tx.prepare_cached(
        "UPDATE visits SET url = coalesce(?2, url), title = coalesce(?3, title) WHERE id = ?1",
    )?
    .execute(params![id, url, title])?;
    Ok(())
}

pub fn record(tx: &Transaction<'_>, visit: &VisitInput) -> StoreResult<Option<Visit>> {
    if visit.is_private || !keeps_url(stored_text(&visit.url)) {
        return Ok(None);
    }
    let url = stored_text(&visit.url).to_owned();
    let title = stored_title(&visit.title);
    tx.prepare_cached(
        "INSERT INTO visits (url, title, visited_ms, space_id, transition) VALUES (?1, ?2, ?3, ?4, ?5)",
    )?
    .execute(params![url, title, visit.visited_ms, visit.space_id, visit.transition.key()])?;
    Ok(Some(Visit {
        id: tx.last_insert_rowid(),
        url,
        title,
        visited_ms: visit.visited_ms,
        space_id: visit.space_id.clone(),
        transition: visit.transition,
    }))
}

pub fn amend(
    tx: &Transaction<'_>,
    id: i64,
    url: Option<&str>,
    title: Option<&str>,
) -> StoreResult<Option<String>> {
    let url = url.map(stored_text).filter(|url| keeps_url(url));
    let title = title.map(stored_title).filter(|t| !t.is_empty());
    if url.is_none() && title.is_none() {
        return Ok(None);
    }
    let mut lookup = tx.prepare_cached("SELECT url FROM visits WHERE id = ?1")?;
    let previous: Option<String> = lookup
        .query_map(params![id], |row| row.get(0))?
        .next()
        .transpose()?;
    if previous.is_some() {
        tx.prepare_cached(
            "UPDATE visits SET url = coalesce(?2, url), title = coalesce(?3, title) WHERE id = ?1",
        )?
        .execute(params![id, url, title])?;
    }
    Ok(previous)
}

pub fn by_id(conn: &Connection, id: i64) -> StoreResult<Option<Visit>> {
    let mut statement =
        conn.prepare_cached(&format!("SELECT {VISIT_COLUMNS} FROM visits WHERE id = ?1"))?;
    let mut rows = statement.query_map(params![id], visit_from_row)?;
    Ok(rows.next().transpose()?)
}

#[must_use]
pub fn group_by_day(newest_first: Vec<Visit>, utc_offset_ms: i64, full: bool) -> HistoryDays {
    let next = if full {
        newest_first.last().map(|v| VisitCursor {
            visited_ms: v.visited_ms,
            id: v.id,
        })
    } else {
        None
    };
    let mut days: Vec<HistoryDay> = Vec::new();
    for visit in newest_first {
        let start = day_start(visit.visited_ms, utc_offset_ms);
        match days.last_mut() {
            Some(day) if day.day_start_ms == start => day.visits.push(visit),
            _ => days.push(HistoryDay {
                day_start_ms: start,
                visits: vec![visit],
            }),
        }
    }
    HistoryDays { days, next }
}

pub fn newest(conn: &Connection, limit: u32) -> StoreResult<Vec<Visit>> {
    let mut statement = conn.prepare_cached(&format!(
        "SELECT {VISIT_COLUMNS} FROM visits ORDER BY visited_ms DESC, id DESC LIMIT ?1"
    ))?;
    let rows = statement.query_map(params![limit], visit_from_row)?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

#[derive(Default)]
struct PageTally {
    visits: u32,
    last_visit_ms: i64,
    title: String,
    titled_at: Option<(i64, i64)>,
}

impl PageTally {
    fn count(&mut self, visited_ms: i64, id: i64, title: &str) {
        if self.visits == 0 || visited_ms > self.last_visit_ms {
            self.last_visit_ms = visited_ms;
        }
        self.visits = self.visits.saturating_add(1);
        if !title.is_empty() && self.titled_at.is_none_or(|at| (visited_ms, id) > at) {
            self.titled_at = Some((visited_ms, id));
            self.title.clear();
            self.title.push_str(title);
        }
    }

    fn into_row(self, url: String) -> HistoryRow {
        HistoryRow {
            url,
            title: self.title,
            visits: self.visits,
            last_visit_ms: self.last_visit_ms,
        }
    }
}

fn text_at<'row>(row: &'row Row<'_>, at: usize) -> rusqlite::Result<&'row str> {
    row.get_ref(at)?.as_str().map_err(|error| {
        rusqlite::Error::FromSqlConversionFailure(at, rusqlite::types::Type::Text, Box::new(error))
    })
}

fn newest_first(a: &HistoryRow, b: &HistoryRow) -> std::cmp::Ordering {
    b.last_visit_ms
        .cmp(&a.last_visit_ms)
        .then_with(|| a.url.cmp(&b.url))
}

const NEWEST_TITLE: &str = "coalesce((SELECT t.title FROM visits t WHERE t.url = g.url AND t.title <> '' \
     ORDER BY t.visited_ms DESC, t.id DESC LIMIT 1), '')";

fn history_row(row: &Row<'_>) -> rusqlite::Result<HistoryRow> {
    Ok(HistoryRow {
        url: row.get(0)?,
        visits: u32::try_from(row.get::<_, i64>(1)?).unwrap_or(u32::MAX),
        last_visit_ms: row.get(2)?,
        title: row.get(3)?,
    })
}

pub fn summary(conn: &Connection, limit: u32) -> StoreResult<Vec<HistoryRow>> {
    let limit = limit.min(SUMMARY_LIMIT);
    if limit <= MOST_SEEKED_SUMMARY {
        summary_by_seek(conn, limit)
    } else {
        summary_by_scan(conn, limit)
    }
}

fn summary_by_seek(conn: &Connection, limit: u32) -> StoreResult<Vec<HistoryRow>> {
    let mut statement = conn.prepare_cached(&format!(
        "SELECT g.url, g.visits, g.last_ms, {NEWEST_TITLE} FROM \
         (SELECT url, count(*) AS visits, max(visited_ms) AS last_ms FROM visits \
          GROUP BY url ORDER BY last_ms DESC, url ASC LIMIT ?1) g \
         ORDER BY g.last_ms DESC, g.url ASC"
    ))?;
    let rows = statement.query_map(params![limit], history_row)?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

fn summary_by_scan(conn: &Connection, limit: u32) -> StoreResult<Vec<HistoryRow>> {
    let limit = usize::try_from(limit).unwrap_or(usize::MAX);
    if limit == 0 {
        return Ok(Vec::new());
    }
    let mut statement = conn.prepare_cached("SELECT url, visited_ms, id, title FROM visits")?;
    let mut rows = statement.query([])?;
    let mut pages: HashMap<String, PageTally> = HashMap::new();
    while let Some(row) = rows.next()? {
        let url = text_at(row, 0)?;
        let tally = match pages.get_mut(url) {
            Some(tally) => tally,
            None => pages.entry(url.to_owned()).or_default(),
        };
        tally.count(row.get(1)?, row.get(2)?, text_at(row, 3)?);
    }
    let mut summary: Vec<HistoryRow> = pages
        .into_iter()
        .map(|(url, tally)| tally.into_row(url))
        .collect();
    if summary.len() > limit {
        summary.select_nth_unstable_by(limit - 1, newest_first);
        summary.truncate(limit);
    }
    summary.sort_unstable_by(newest_first);
    Ok(summary)
}

pub fn summary_of(conn: &Connection, url: &str) -> StoreResult<Option<HistoryRow>> {
    let mut statement =
        conn.prepare_cached("SELECT visited_ms, id, title FROM visits WHERE url = ?1")?;
    let mut rows = statement.query(params![url])?;
    let mut tally = PageTally::default();
    while let Some(row) = rows.next()? {
        tally.count(row.get(0)?, row.get(1)?, text_at(row, 2)?);
    }
    Ok((tally.visits > 0).then(|| tally.into_row(url.to_owned())))
}

#[must_use]
pub fn search_words(text: &str) -> Vec<String> {
    text.split_whitespace()
        .take(MOST_WORDS)
        .map(|word| clamp_text(word, 256))
        .collect()
}

pub fn page(
    conn: &Connection,
    before: Option<VisitCursor>,
    words: &[String],
    limit: u32,
) -> StoreResult<Vec<Visit>> {
    let mut sql = format!("SELECT {VISIT_COLUMNS} FROM visits");
    let mut clauses: Vec<&str> = Vec::new();
    let mut values: Vec<rusqlite::types::Value> = Vec::new();
    if let Some(cursor) = before {
        clauses.push("(visited_ms < ? OR (visited_ms = ? AND id < ?))");
        values.push(cursor.visited_ms.into());
        values.push(cursor.visited_ms.into());
        values.push(cursor.id.into());
    }
    for word in words.iter().take(MOST_WORDS) {
        clauses.push("(title LIKE ? ESCAPE '\\' OR url LIKE ? ESCAPE '\\')");
        let pattern = like_pattern(word);
        values.push(pattern.clone().into());
        values.push(pattern.into());
    }
    if !clauses.is_empty() {
        sql.push_str(" WHERE ");
        sql.push_str(&clauses.join(" AND "));
    }
    sql.push_str(" ORDER BY visited_ms DESC, id DESC LIMIT ?");
    values.push(i64::from(limit.min(LONGEST_PAGE)).into());
    let mut statement = conn.prepare_cached(&sql)?;
    let rows = statement.query_map(rusqlite::params_from_iter(values), visit_from_row)?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

pub fn delete_urls(
    tx: &Transaction<'_>,
    urls: &[String],
    space: Option<Option<&str>>,
) -> StoreResult<u64> {
    let mut removed = 0u64;
    for chunk in urls.chunks(ID_CHUNK) {
        let marks = vec!["?"; chunk.len()].join(",");
        let mut values: Vec<rusqlite::types::Value> =
            chunk.iter().map(|url| url.clone().into()).collect();
        let filter = match space {
            None => String::new(),
            Some(None) => " AND space_id IS NULL".to_owned(),
            Some(Some(space)) => {
                values.push(space.to_owned().into());
                " AND space_id = ?".to_owned()
            }
        };
        let changed = tx.execute(
            &format!("DELETE FROM visits WHERE url IN ({marks}){filter}"),
            rusqlite::params_from_iter(values),
        )?;
        removed = removed.saturating_add(u64::try_from(changed).unwrap_or(0));
    }
    Ok(removed)
}

pub fn delete_visits(tx: &Transaction<'_>, ids: &[i64]) -> StoreResult<Vec<i64>> {
    if ids.len() > MOST_DELETED_IDS {
        return Err(StoreError::Invalid("visit ids"));
    }
    let mut removed = Vec::new();
    for id in ids {
        let changed = tx
            .prepare_cached("DELETE FROM visits WHERE id = ?1")?
            .execute(params![id])?;
        if changed > 0 {
            removed.push(*id);
        }
    }
    Ok(removed)
}

pub fn delete_range(tx: &Transaction<'_>, from_ms: i64, to_ms: i64) -> StoreResult<u64> {
    if from_ms > to_ms {
        return Err(StoreError::Invalid("range"));
    }
    let changed = tx.execute(
        "DELETE FROM visits WHERE visited_ms >= ?1 AND visited_ms < ?2",
        params![from_ms, to_ms],
    )?;
    Ok(u64::try_from(changed).unwrap_or(0))
}

pub fn delete_all(tx: &Transaction<'_>) -> StoreResult<u64> {
    let changed = tx.execute("DELETE FROM visits", [])?;
    Ok(u64::try_from(changed).unwrap_or(0))
}

pub fn prune_before(tx: &Transaction<'_>, cutoff_ms: i64) -> StoreResult<u64> {
    let changed = tx.execute(
        "DELETE FROM visits WHERE visited_ms < ?1",
        params![cutoff_ms],
    )?;
    Ok(u64::try_from(changed).unwrap_or(0))
}

pub fn count(conn: &Connection) -> StoreResult<u64> {
    let n: i64 = conn.query_row("SELECT count(*) FROM visits", [], |row| row.get(0))?;
    Ok(u64::try_from(n).unwrap_or(0))
}

#[cfg(test)]
#[path = "history_tests.rs"]
mod tests;
