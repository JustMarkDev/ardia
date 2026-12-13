use std::collections::BTreeMap;
use std::path::Path;

use base64::Engine as _;
use rusqlite::{Connection, OpenFlags, params};

use ardia_omnibox::safety::{LONGEST_ID, LONGEST_TITLE, clamp_text, is_clean_id, is_clean_url};

use super::{Baseline, ImportBatches, Phase, SHARE_KEY_PREFIX};
use crate::history::{Transition, keeps_url};
use crate::settings::SettingKey;
use crate::tabs::{Tab, TabOrigin};

const LONGEST_STATE: usize = 8 * 1024 * 1024;
const MOST_SETTLED_SHARES: u16 = 10_000;
const MOST_SEEN_TABS: u16 = 10_000;
const UNSEEN_TAB: &str = "(?3 IS NULL OR (?4 IS NULL AND created > ?3) \
     OR (?4 IS NOT NULL AND id NOT IN (SELECT value FROM json_each(?4))))";

pub(super) enum Batch {
    Tabs(Vec<Tab>),
    States(Vec<(String, Vec<u8>)>),
    Visits(Vec<(String, String, i64, Option<String>, Transition)>),
    Preferences(Vec<Preference>),
}

pub(super) struct Preference {
    pub(super) key: SettingKey,
    pub(super) value: String,
    pub(super) replaces: Option<String>,
}

pub(super) struct Read {
    pub(super) batch: Batch,
    pub(super) last: Option<String>,
    pub(super) exhausted: bool,
    pub(super) skipped: u32,
}

fn columns(conn: &Connection, table: &str) -> Vec<String> {
    let Ok(mut statement) = conn.prepare(&format!("PRAGMA table_info({table})")) else {
        return Vec::new();
    };
    statement
        .query_map([], |row| row.get::<_, String>(1))
        .map_or_default(|rows| rows.filter_map(Result::ok).collect())
}

fn finite(value: Option<f64>) -> f64 {
    value.filter(|v| v.is_finite()).unwrap_or(0.0)
}

fn clean_optional(value: Option<String>) -> Option<String> {
    value.filter(|v| is_clean_url(v) && !v.is_empty())
}

fn count_where(conn: &Connection, sql: &str) -> u32 {
    conn.query_row(sql, [], |row| row.get::<_, i64>(0))
        .ok()
        .and_then(|n| u32::try_from(n).ok())
        .unwrap_or(0)
}

fn after_text(after: Option<&str>) -> &str {
    after.unwrap_or("")
}

fn after_number(after: Option<&str>) -> i64 {
    after.and_then(|a| a.parse().ok()).unwrap_or(i64::MIN)
}

fn seen_tabs(since: Option<&Baseline>) -> Option<String> {
    since
        .and_then(|s| s.tab_ids.as_ref())
        .and_then(|ids| serde_json::to_string(ids).ok())
}

type TabRow = (
    Option<String>,
    Option<String>,
    Option<i64>,
    Option<i64>,
    Option<i64>,
    Option<f64>,
    Option<String>,
    Option<String>,
    Option<String>,
    Option<String>,
    Option<String>,
    Option<String>,
    Option<String>,
    Option<String>,
);

fn tab_of(id: &str, row: TabRow) -> Option<Tab> {
    let (
        url,
        title,
        created,
        last,
        archived,
        position,
        space,
        favicon,
        theme,
        snapshot,
        origin,
        received,
        from,
        pinned,
    ) = row;
    let url = url?;
    if !is_clean_id(id) || !is_clean_url(&url) || url.is_empty() {
        return None;
    }
    let created = created.unwrap_or(0);
    Some(Tab {
        id: id.to_owned(),
        url,
        title: clamp_text(&title.unwrap_or_default(), LONGEST_TITLE),
        created_ms: created,
        last_active_ms: last.unwrap_or(created),
        archived_at_ms: archived,
        position: finite(position),
        space_id: space.filter(|s| is_clean_id(s)),
        favicon_url: clean_optional(favicon),
        theme_color: theme.filter(|t| t.len() <= 16 && t.is_ascii()),
        snapshot_file: clean_optional(snapshot),
        origin: TabOrigin::from_key(origin.as_deref().unwrap_or("typed")),
        received_key: received.filter(|k| is_clean_id(k)),
        received_from_device: from.filter(|d| is_clean_id(d)),
        pinned_key: pinned.filter(|k| is_clean_id(k)),
        is_private: false,
    })
}

fn read_tabs(
    conn: &Connection,
    after: Option<&str>,
    limits: ImportBatches,
    since: Option<&Baseline>,
) -> Option<Read> {
    let present = columns(conn, "tabs");
    if present.is_empty() {
        return None;
    }
    let pinned = if present.iter().any(|c| c == "pinnedKey") {
        "pinnedKey"
    } else {
        "NULL"
    };
    let sql = format!(
        "SELECT id, url, title, created, lastActive, archivedAt, position, profileSyncId, faviconUrl, \
         themeColorHex, snapshotFileName, origin, receivedKey, receivedFromDevice, {pinned} FROM tabs \
         WHERE id > ?1 AND {UNSEEN_TAB} ORDER BY id LIMIT ?2"
    );
    let mut statement = conn.prepare(&sql).ok()?;
    let created = since.map(|s| s.created);
    let seen = seen_tabs(since);
    let mapped = statement
        .query_map(
            params![after_text(after), limits.rows, created, seen],
            |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    (
                        row.get::<_, Option<String>>(1)?,
                        row.get::<_, Option<String>>(2)?,
                        row.get::<_, Option<i64>>(3)?,
                        row.get::<_, Option<i64>>(4)?,
                        row.get::<_, Option<i64>>(5)?,
                        row.get::<_, Option<f64>>(6)?,
                        row.get::<_, Option<String>>(7)?,
                        row.get::<_, Option<String>>(8)?,
                        row.get::<_, Option<String>>(9)?,
                        row.get::<_, Option<String>>(10)?,
                        row.get::<_, Option<String>>(11)?,
                        row.get::<_, Option<String>>(12)?,
                        row.get::<_, Option<String>>(13)?,
                        row.get::<_, Option<String>>(14)?,
                    ),
                ))
            },
        )
        .ok()?;
    let mut read = Read {
        batch: Batch::Tabs(Vec::new()),
        last: None,
        exhausted: true,
        skipped: 0,
    };
    let mut tabs = Vec::new();
    let mut seen = 0u32;
    for row in mapped {
        seen = seen.saturating_add(1);
        let Ok((id, row)) = row else {
            read.skipped = read.skipped.saturating_add(1);
            continue;
        };
        match tab_of(&id, row) {
            Some(tab) => tabs.push(tab),
            None => read.skipped = read.skipped.saturating_add(1),
        }
        read.last = Some(id);
    }
    read.exhausted = seen < limits.rows || read.last.is_none();
    if read.exhausted {
        read.skipped = read.skipped.saturating_add(count_where(
            conn,
            "SELECT count(*) FROM tabs WHERE id IS NULL",
        ));
    }
    read.batch = Batch::Tabs(tabs);
    Some(read)
}

fn decode_state(value: rusqlite::types::Value) -> Option<Vec<u8>> {
    let bytes = match value {
        rusqlite::types::Value::Text(text) => base64::engine::general_purpose::STANDARD
            .decode(text.trim())
            .ok()?,
        rusqlite::types::Value::Blob(blob) => blob,
        _ => return None,
    };
    (!bytes.is_empty() && bytes.len() <= LONGEST_STATE).then_some(bytes)
}

fn read_states(
    conn: &Connection,
    after: Option<&str>,
    limits: ImportBatches,
    since: Option<&Baseline>,
) -> Option<Read> {
    let sql = if since.is_some() {
        format!(
            "SELECT id, data FROM tab_state WHERE id > ?1 \
             AND id IN (SELECT id FROM tabs WHERE {UNSEEN_TAB}) ORDER BY id LIMIT ?2"
        )
    } else {
        "SELECT id, data FROM tab_state WHERE id > ?1 ORDER BY id LIMIT ?2".to_owned()
    };
    let mut statement = conn.prepare(&sql).ok()?;
    let mut rows = match since {
        Some(since) => statement.query(params![
            after_text(after),
            limits.rows,
            since.created,
            seen_tabs(Some(since))
        ]),
        None => statement.query(params![after_text(after), limits.rows]),
    }
    .ok()?;
    let mut read = Read {
        batch: Batch::States(Vec::new()),
        last: None,
        exhausted: false,
        skipped: 0,
    };
    let mut states = Vec::new();
    let mut seen = 0u32;
    let mut bytes = 0usize;
    loop {
        let Ok(Some(row)) = rows.next() else {
            read.exhausted = true;
            break;
        };
        seen = seen.saturating_add(1);
        let Ok(id) = row.get::<_, String>(0) else {
            read.skipped = read.skipped.saturating_add(1);
            continue;
        };
        let data = row
            .get::<_, rusqlite::types::Value>(1)
            .ok()
            .and_then(decode_state);
        match data {
            Some(data) if is_clean_id(&id) => {
                bytes = bytes.saturating_add(data.len());
                states.push((id.clone(), data));
            }
            _ => read.skipped = read.skipped.saturating_add(1),
        }
        read.last = Some(id);
        if bytes >= limits.bytes || seen >= limits.rows {
            break;
        }
    }
    if read.exhausted {
        read.skipped = read.skipped.saturating_add(count_where(
            conn,
            "SELECT count(*) FROM tab_state WHERE id IS NULL",
        ));
    }
    read.batch = Batch::States(states);
    Some(read)
}

fn read_visits(
    conn: &Connection,
    after: Option<&str>,
    limits: ImportBatches,
    since: Option<&Baseline>,
) -> Option<Read> {
    let mut statement = conn
        .prepare(
            "SELECT id, url, title, visitedAt, profileSyncId, transition FROM visits \
             WHERE id > ?1 AND (?3 IS NULL OR id > ?3 OR visitedAt > ?4) ORDER BY id LIMIT ?2",
        )
        .ok()?;
    let (visit_id, visited) = (since.map(|s| s.visit_id), since.map(|s| s.visited));
    let mapped = statement
        .query_map(
            params![after_number(after), limits.rows, visit_id, visited],
            |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, Option<String>>(1)?,
                    row.get::<_, Option<String>>(2)?,
                    row.get::<_, Option<i64>>(3)?,
                    row.get::<_, Option<String>>(4)?,
                    row.get::<_, Option<String>>(5)?,
                ))
            },
        )
        .ok()?;
    let mut read = Read {
        batch: Batch::Visits(Vec::new()),
        last: None,
        exhausted: false,
        skipped: 0,
    };
    let mut visits = Vec::new();
    let mut seen = 0u32;
    for row in mapped {
        seen = seen.saturating_add(1);
        match row {
            Ok((id, Some(url), title, Some(at), space, transition)) => {
                if keeps_url(&url) {
                    visits.push((
                        url,
                        clamp_text(&title.unwrap_or_default(), LONGEST_TITLE),
                        at,
                        space.filter(|s| is_clean_id(s)),
                        Transition::from_key(transition.as_deref().unwrap_or("other")),
                    ));
                } else {
                    read.skipped = read.skipped.saturating_add(1);
                }
                read.last = Some(id.to_string());
            }
            Ok((id, ..)) => {
                read.skipped = read.skipped.saturating_add(1);
                read.last = Some(id.to_string());
            }
            Err(_) => read.skipped = read.skipped.saturating_add(1),
        }
    }
    read.exhausted = seen < limits.rows;
    read.batch = Batch::Visits(visits);
    Some(read)
}

fn preference_value(key: SettingKey, raw: &str) -> Option<String> {
    let mapped = match (key, raw) {
        (SettingKey::SwipeNavigation, "edges") => "screenEdges",
        (SettingKey::SwipeNavigation, "off") => "disabled",
        _ => raw,
    };
    key.parse(mapped).map(|_| mapped.to_owned())
}

fn changed_preference(
    setting: SettingKey,
    raw: &str,
    value: String,
    known: Option<&BTreeMap<String, String>>,
) -> Option<Preference> {
    let Some(known) = known else {
        return Some(Preference {
            key: setting,
            value,
            replaces: None,
        });
    };
    let before = known.get(setting.key());
    if before.is_some_and(|before| before == raw) {
        return None;
    }
    let replaces = before.and_then(|before| preference_value(setting, before));
    (replaces.as_deref() != Some(value.as_str())).then_some(Preference {
        key: setting,
        value,
        replaces,
    })
}

fn read_preferences(
    conn: &Connection,
    after: Option<&str>,
    limits: ImportBatches,
    since: Option<&Baseline>,
) -> Option<Read> {
    let known = match since {
        Some(since) => Some(since.preferences.as_ref()?),
        None => None,
    };
    let mut statement = conn
        .prepare("SELECT key, value FROM preferences WHERE key > ?1 ORDER BY key LIMIT ?2")
        .ok()?;
    let mapped = statement
        .query_map(params![after_text(after), limits.rows], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, Option<String>>(1)?))
        })
        .ok()?;
    let mut preferences = Vec::new();
    let mut last = None;
    let mut seen = 0u32;
    for row in mapped {
        seen = seen.saturating_add(1);
        let Ok((key, raw)) = row else {
            continue;
        };
        if let Some(raw) = raw
            && let Some(setting) = SettingKey::from_key(&key)
            && setting != SettingKey::LegacySettled
            && let Some(value) = preference_value(setting, &raw)
            && let Some(preference) = changed_preference(setting, &raw, value, known)
        {
            preferences.push(preference);
        }
        last = Some(key);
    }
    Some(Read {
        batch: Batch::Preferences(preferences),
        last,
        exhausted: seen < limits.rows,
        skipped: 0,
    })
}

pub(super) fn read_batch(
    conn: &Connection,
    phase: Phase,
    after: Option<&str>,
    limits: ImportBatches,
    since: Option<&Baseline>,
) -> Option<Read> {
    match phase {
        Phase::Tabs => read_tabs(conn, after, limits, since),
        Phase::States => read_states(conn, after, limits, since),
        Phase::Visits => read_visits(conn, after, limits, since),
        Phase::Preferences => read_preferences(conn, after, limits, since),
        Phase::Done => None,
    }
}

fn largest(conn: &Connection, table: &str, column: &str) -> i64 {
    if columns(conn, table).is_empty() {
        return i64::MIN;
    }
    conn.query_row(&format!("SELECT max({column}) FROM {table}"), [], |row| {
        row.get::<_, Option<i64>>(0)
    })
    .map_or(i64::MAX, |found| found.unwrap_or(i64::MIN))
}

fn known_preferences(conn: &Connection) -> BTreeMap<String, String> {
    let mut known = BTreeMap::new();
    let Ok(mut statement) = conn.prepare("SELECT key, value FROM preferences") else {
        return known;
    };
    let Ok(rows) = statement.query_map([], |row| {
        Ok((row.get::<_, String>(0)?, row.get::<_, Option<String>>(1)?))
    }) else {
        return known;
    };
    for (key, raw) in rows.filter_map(Result::ok) {
        if let Some(raw) = raw
            && SettingKey::from_key(&key).is_some()
        {
            known.insert(key, raw);
        }
    }
    known
}

fn tab_ids(conn: &Connection) -> Option<Vec<String>> {
    if columns(conn, "tabs").is_empty() {
        return Some(Vec::new());
    }
    let mut statement = conn
        .prepare("SELECT id FROM tabs WHERE typeof(id) = 'text' AND length(CAST(id AS BLOB)) <= ?2 ORDER BY id LIMIT ?1")
        .ok()?;
    let ids = statement
        .query_map(
            params![
                MOST_SEEN_TABS.saturating_add(1),
                i64::try_from(LONGEST_ID).ok()?
            ],
            |row| row.get::<_, String>(0),
        )
        .ok()?
        .collect::<Result<Vec<_>, _>>()
        .ok()?;
    (ids.len() <= usize::from(MOST_SEEN_TABS)).then_some(ids)
}

pub(super) fn baseline_of(conn: &Connection) -> Baseline {
    Baseline {
        created: largest(conn, "tabs", "created"),
        visit_id: largest(conn, "visits", "id"),
        visited: largest(conn, "visits", "visitedAt"),
        preferences: Some(known_preferences(conn)),
        tab_ids: tab_ids(conn),
    }
}

pub(super) fn open_source(path: &Path) -> rusqlite::Result<(Connection, i64, bool)> {
    let flags = OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    let conn = Connection::open_with_flags(path, flags)?;
    let version = conn.query_row("PRAGMA user_version", [], |row| row.get(0))?;
    let empty = conn.query_row(
        "SELECT NOT EXISTS(SELECT 1 FROM sqlite_master)",
        [],
        |row| row.get(0),
    )?;
    Ok((conn, version, empty))
}

fn is_share_id(id: &str) -> bool {
    id.len() == 36 && uuid::Uuid::parse_str(id).is_ok()
}

pub(super) fn settled_shares(conn: &Connection) -> Vec<String> {
    let mut ids = Vec::new();
    for sql in [
        "SELECT key FROM share_add_acknowledgements WHERE key GLOB 'share-*' LIMIT ?1",
        "SELECT receivedKey FROM tabs WHERE receivedKey GLOB 'share-*' LIMIT ?1",
    ] {
        let Ok(mut statement) = conn.prepare(sql) else {
            continue;
        };
        let Ok(keys) =
            statement.query_map(params![MOST_SETTLED_SHARES], |row| row.get::<_, String>(0))
        else {
            continue;
        };
        ids.extend(keys.filter_map(Result::ok).filter_map(|key| {
            key.strip_prefix(SHARE_KEY_PREFIX)
                .filter(|id| is_share_id(id))
                .map(str::to_ascii_lowercase)
        }));
    }
    ids.sort();
    ids.dedup();
    ids.truncate(usize::from(MOST_SETTLED_SHARES));
    ids
}
