use crate::delta::{Delta, MetaKey, Record};
use crate::error::{Result, StorageError};
use crate::layout::Moved;
use crate::lists::{Lists, detach_from_splits, group_members};
use crate::mailbox::{Sequenced, fresh};
use crate::schema;
use crate::snapshot::{Row, Shape, Slot, SlotKind, Snapshot, Table, created_position};
use crate::tiers::{BootTarget, boot_window};
use rusqlite::{
    Connection, OpenFlags, OptionalExtension, Transaction, TransactionBehavior, params,
};
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

pub const BOOT_META: [&str; 7] = [
    "version",
    "focusedWindowId",
    "windowOrder",
    "profileOrder",
    "lastProfileId",
    "settings",
    "settingsMeta",
];

const BOOT_META_SQL: &str = "('version','focusedWindowId','windowOrder','profileOrder','lastProfileId','settings','settingsMeta')";

#[derive(Clone, Debug, PartialEq)]
pub struct BootSlice {
    pub target: BootTarget<String>,
    pub snapshot: Snapshot,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ApplyReport {
    pub applied: usize,
    pub stale: usize,
    pub refused: usize,
    pub applied_seq: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pragmas {
    pub journal_mode: String,
    pub synchronous: String,
    pub foreign_keys: String,
}

pub struct Store {
    conn: Connection,
    path: PathBuf,
}

pub(crate) enum Tier<'a> {
    All,
    Eager(&'a BootTarget<String>),
    Deferred(&'a BootTarget<String>),
}

impl Store {
    pub fn open(path: &Path) -> Result<Store> {
        let flags = OpenFlags::SQLITE_OPEN_READ_WRITE
            | OpenFlags::SQLITE_OPEN_CREATE
            | OpenFlags::SQLITE_OPEN_NO_MUTEX;
        let mut conn = Connection::open_with_flags(path, flags)?;
        schema::configure(&conn)?;
        schema::migrate(&mut conn)?;
        schema::verify(&conn)?;
        Ok(Store {
            conn,
            path: path.to_path_buf(),
        })
    }

    pub fn open_existing(path: &Path) -> Result<Store> {
        let flags = OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX;
        let mut conn = Connection::open_with_flags(path, flags)?;
        schema::initialized(&conn)?;
        schema::configure(&conn)?;
        schema::migrate(&mut conn)?;
        schema::verify(&conn)?;
        Ok(Store {
            conn,
            path: path.to_path_buf(),
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn verify(&self) -> Result<()> {
        schema::verify(&self.conn)
    }

    pub fn checkpoint(&self) -> Result<()> {
        let (busy, log, moved): (i64, i64, i64) =
            self.conn
                .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |row| {
                    Ok((row.get(0)?, row.get(1)?, row.get(2)?))
                })?;
        if busy != 0 {
            return Err(StorageError::CheckpointBusy { log, moved });
        }
        Ok(())
    }

    pub fn pragmas(&self) -> Result<Pragmas> {
        let read = |name: &str| -> Result<String> {
            Ok(self
                .conn
                .query_row(&format!("PRAGMA {name}"), [], |row| {
                    row.get::<_, rusqlite::types::Value>(0)
                })
                .map(|value| match value {
                    rusqlite::types::Value::Integer(n) => n.to_string(),
                    rusqlite::types::Value::Text(text) => text,
                    other => format!("{other:?}"),
                })?)
        };
        Ok(Pragmas {
            journal_mode: read("journal_mode")?,
            synchronous: read("synchronous")?,
            foreign_keys: read("foreign_keys")?,
        })
    }

    pub fn set_synchronous_full(&self, full: bool) -> Result<()> {
        let level = if full { "FULL" } else { "NORMAL" };
        self.conn.pragma_update(None, "synchronous", level)?;
        Ok(())
    }

    pub fn applied_seq(&self) -> Result<u64> {
        let seq: i64 =
            self.conn
                .query_row("SELECT applied_seq FROM writer WHERE id = 1", [], |row| {
                    row.get(0)
                })?;
        Ok(u64::try_from(seq).unwrap_or(0))
    }

    pub fn import(&mut self, snapshot: &Snapshot) -> Result<()> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        replace_all(&tx, snapshot)?;
        tx.commit()?;
        Ok(())
    }

    pub fn load_full(&self) -> Result<Snapshot> {
        self.load_full_between(&mut |_| Ok(()))
    }

    fn load_full_between(&self, between: &mut dyn FnMut(Table) -> Result<()>) -> Result<Snapshot> {
        let tx = self.conn.unchecked_transaction()?;
        let mut snapshot = Snapshot {
            slots: load_slots(&tx)?,
            meta: load_meta(&tx, "SELECT key, body FROM meta")?,
            rows: Default::default(),
        };
        for table in Table::ALL {
            *snapshot.table_mut(table) = load_rows(&tx, table, &Tier::All)?;
            between(table)?;
        }
        tx.commit()?;
        Ok(snapshot)
    }

    pub fn hydrate(&self) -> Result<Hydration<'_>> {
        let tx = self.conn.unchecked_transaction()?;
        tx.query_row(
            "SELECT applied_seq FROM writer WHERE id = 1",
            [],
            |_| Ok(()),
        )?;
        Ok(Hydration { tx, target: None })
    }

    pub fn apply_batch(&mut self, batch: &[Sequenced<Delta>]) -> Result<ApplyReport> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let before: i64 =
            tx.query_row("SELECT applied_seq FROM writer WHERE id = 1", [], |row| {
                row.get(0)
            })?;
        let mut report = ApplyReport {
            applied_seq: u64::try_from(before).unwrap_or(0),
            ..ApplyReport::default()
        };
        for entry in batch {
            if !fresh(entry.seq, report.applied_seq) {
                report.stale += 1;
                continue;
            }
            match apply_one(&tx, &entry.delta, entry.origin)? {
                Moved::Applied => report.applied += 1,
                Moved::MissingWindow | Moved::MissingGroup | Moved::MissingTab => {
                    report.refused += 1
                }
            }
            report.applied_seq = entry.seq;
        }
        tx.execute(
            "UPDATE writer SET applied_seq = ?1 WHERE id = 1",
            [i64::try_from(report.applied_seq).unwrap_or(i64::MAX)],
        )?;
        tx.commit()?;
        Ok(report)
    }
}

pub struct Hydration<'a> {
    tx: Transaction<'a>,
    target: Option<BootTarget<String>>,
}

impl Hydration<'_> {
    pub fn load_active_window_fast(&mut self) -> Result<BootSlice> {
        let meta = load_meta(
            &self.tx,
            &format!("SELECT key, body FROM meta WHERE key IN {BOOT_META_SQL}"),
        )?;
        let target = boot_target(&self.tx, &meta)?;
        let mut snapshot = Snapshot {
            slots: load_slots(&self.tx)?,
            meta,
            rows: Default::default(),
        };
        let tier = Tier::Eager(&target);
        for table in Table::ALL {
            *snapshot.table_mut(table) = load_rows(&self.tx, table, &tier)?;
        }
        self.target = Some(target.clone());
        Ok(BootSlice { target, snapshot })
    }

    pub fn load_deferred_tabs(self) -> Result<Snapshot> {
        let target = match self.target {
            Some(target) => target,
            None => {
                let meta = load_meta(
                    &self.tx,
                    &format!("SELECT key, body FROM meta WHERE key IN {BOOT_META_SQL}"),
                )?;
                boot_target(&self.tx, &meta)?
            }
        };
        let mut snapshot = Snapshot {
            slots: Vec::new(),
            meta: load_meta(
                &self.tx,
                &format!("SELECT key, body FROM meta WHERE key NOT IN {BOOT_META_SQL}"),
            )?,
            rows: Default::default(),
        };
        let tier = Tier::Deferred(&target);
        for table in Table::ALL {
            *snapshot.table_mut(table) = load_rows(&self.tx, table, &tier)?;
        }
        self.tx.commit()?;
        Ok(snapshot)
    }
}

fn boot_target(conn: &Connection, meta: &BTreeMap<String, Value>) -> Result<BootTarget<String>> {
    let windows: Vec<String> = conn
        .prepare_cached("SELECT key FROM windows ORDER BY position, key")?
        .query_map([], |row| row.get(0))?
        .collect::<std::result::Result<_, _>>()?;
    let focused = meta
        .get("focusedWindowId")
        .and_then(Value::as_str)
        .map(str::to_owned);
    let order: Vec<String> = meta
        .get("windowOrder")
        .and_then(Value::as_array)
        .map(|ids| {
            ids.iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default();
    let Some(window) = boot_window(focused.as_ref(), &order, &windows).cloned() else {
        return Ok(BootTarget::default());
    };
    let row = conn
        .prepare_cached("SELECT key, position, body FROM windows WHERE key = ?1")?
        .query_row([&window], row_of(Table::Windows))
        .optional()?
        .transpose()?;
    let profile = row.as_ref().and_then(Row::profile_id).map(str::to_owned);
    let active_tab = row.as_ref().and_then(Row::active_tab).map(str::to_owned);
    Ok(BootTarget {
        window: Some(window),
        profile,
        active_tab,
    })
}

pub(crate) fn row_of(table: Table) -> impl Fn(&rusqlite::Row<'_>) -> rusqlite::Result<Result<Row>> {
    move |row| {
        let key: String = row.get(0)?;
        let position: i64 = row.get(1)?;
        let text: String = row.get(2)?;
        Ok(serde_json::from_str(&text)
            .map(|body| Row {
                key,
                position,
                body,
            })
            .map_err(|source| StorageError::Body {
                table: table.name(),
                source,
            }))
    }
}

fn predicate(table: Table, tier: &Tier<'_>) -> &'static str {
    let eager = match table {
        Table::Windows => "(key IS ?1)",
        Table::Profiles => "(?1 IS NOT NULL AND key IS ?2)",
        Table::Tabs => {
            "((?1 IS NOT NULL AND window_id IS ?1 AND profile_id IS ?2) OR (?1 IS NOT NULL AND key IS ?3))"
        }
        Table::Groups => "(?1 IS NOT NULL AND window_id IS ?1 AND profile_id IS ?2)",
        Table::Splits => "(?1 IS NOT NULL AND window_id IS ?1)",
    };
    match (tier, table) {
        (Tier::All, _) => "",
        (Tier::Eager(_), _) => eager,
        (Tier::Deferred(_), Table::Windows) => "(NOT (key IS ?1))",
        (Tier::Deferred(_), Table::Profiles) => "(NOT (?1 IS NOT NULL AND key IS ?2))",
        (Tier::Deferred(_), Table::Tabs) => {
            "(NOT ((?1 IS NOT NULL AND window_id IS ?1 AND profile_id IS ?2) OR (?1 IS NOT NULL AND key IS ?3)))"
        }
        (Tier::Deferred(_), Table::Groups) => {
            "(NOT (?1 IS NOT NULL AND window_id IS ?1 AND profile_id IS ?2))"
        }
        (Tier::Deferred(_), Table::Splits) => "(NOT (?1 IS NOT NULL AND window_id IS ?1))",
    }
}

pub(crate) fn load_rows(conn: &Connection, table: Table, tier: &Tier<'_>) -> Result<Vec<Row>> {
    let filter = predicate(table, tier);
    let sql = if filter.is_empty() {
        format!(
            "SELECT key, position, body FROM {} ORDER BY position, key",
            table.name()
        )
    } else {
        format!(
            "SELECT key, position, body FROM {} WHERE {filter} ORDER BY position, key",
            table.name()
        )
    };
    let mut stmt = conn.prepare_cached(&sql)?;
    let rows = match tier {
        Tier::All => stmt.query_map([], row_of(table))?.collect::<Vec<_>>(),
        Tier::Eager(target) | Tier::Deferred(target) => {
            let needed = stmt.parameter_count();
            let values = [&target.window, &target.profile, &target.active_tab];
            let bound = &values[..needed.min(values.len())];
            stmt.query_map(rusqlite::params_from_iter(bound.iter()), row_of(table))?
                .collect::<Vec<_>>()
        }
    };
    rows.into_iter()
        .map(|row| row.map_err(StorageError::from).and_then(|r| r))
        .collect()
}

fn load_slots(conn: &Connection) -> Result<Vec<Slot>> {
    let mut stmt = conn.prepare_cached(
        "SELECT name, position, kind, explicit FROM slots ORDER BY position, name",
    )?;
    let raw = stmt
        .query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, i64>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, bool>(3)?,
            ))
        })?
        .collect::<std::result::Result<Vec<_>, _>>()?;
    raw.into_iter()
        .map(|(name, position, kind, explicit)| {
            let kind = parse_kind(&kind)
                .ok_or_else(|| StorageError::Integrity(format!("unknown slot kind {kind}")))?;
            Ok(Slot {
                name,
                position,
                kind,
                explicit,
            })
        })
        .collect()
}

fn kind_code(kind: SlotKind) -> String {
    match kind {
        SlotKind::Meta => "meta".to_owned(),
        SlotKind::Rows(table, shape) => format!("rows:{}:{}", table.name(), shape.code()),
    }
}

fn parse_kind(code: &str) -> Option<SlotKind> {
    if code == "meta" {
        return Some(SlotKind::Meta);
    }
    let mut parts = code.split(':');
    let (Some("rows"), Some(table), Some(shape), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return None;
    };
    let shape = match shape {
        "array" => Shape::Array,
        "object" => Shape::Object,
        _ => return None,
    };
    Some(SlotKind::Rows(Table::from_name(table)?, shape))
}

fn load_meta(conn: &Connection, sql: &str) -> Result<BTreeMap<String, Value>> {
    let mut stmt = conn.prepare_cached(sql)?;
    let raw = stmt
        .query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })?
        .collect::<std::result::Result<Vec<_>, _>>()?;
    raw.into_iter()
        .map(|(key, text)| {
            serde_json::from_str(&text)
                .map(|value| (key, value))
                .map_err(|source| StorageError::Body {
                    table: "meta",
                    source,
                })
        })
        .collect()
}

fn text(table: &'static str, body: &Value) -> Result<String> {
    serde_json::to_string(body).map_err(|source| StorageError::Body { table, source })
}

fn replace_all(tx: &Transaction<'_>, snapshot: &Snapshot) -> Result<()> {
    tx.execute_batch(
        "DELETE FROM meta; DELETE FROM slots; DELETE FROM profiles; DELETE FROM windows; DELETE FROM tabs; DELETE FROM groups; DELETE FROM splits;",
    )?;
    {
        let mut slot = tx.prepare_cached(
            "INSERT INTO slots (name, position, kind, explicit) VALUES (?1, ?2, ?3, ?4)",
        )?;
        for s in &snapshot.slots {
            slot.execute(params![s.name, s.position, kind_code(s.kind), s.explicit])?;
        }
        let mut meta = tx.prepare_cached("INSERT INTO meta (key, body) VALUES (?1, ?2)")?;
        for (key, value) in &snapshot.meta {
            meta.execute(params![key, text("meta", value)?])?;
        }
    }
    for table in Table::ALL {
        for row in snapshot.table(table) {
            put_row(tx, table, row, true)?;
        }
    }
    Ok(())
}

pub(crate) fn put_row(
    tx: &Transaction<'_>,
    table: Table,
    row: &Row,
    move_position: bool,
) -> Result<()> {
    let body = text(table.name(), &row.body)?;
    let keep = if move_position {
        ", position = excluded.position"
    } else {
        ""
    };
    let sql = match table {
        Table::Profiles => format!(
            "INSERT INTO profiles (key, position, body) VALUES (?1, ?2, ?3) ON CONFLICT(key) DO UPDATE SET body = excluded.body{keep}"
        ),
        Table::Windows => format!(
            "INSERT INTO windows (key, position, body, profile_id) VALUES (?1, ?2, ?3, ?4) ON CONFLICT(key) DO UPDATE SET body = excluded.body, profile_id = excluded.profile_id{keep}"
        ),
        Table::Tabs | Table::Groups | Table::Splits => format!(
            "INSERT INTO {} (key, position, body, profile_id, window_id) VALUES (?1, ?2, ?3, ?4, ?5) ON CONFLICT(key) DO UPDATE SET body = excluded.body, profile_id = excluded.profile_id, window_id = excluded.window_id{keep}",
            table.name()
        ),
    };
    let mut stmt = tx.prepare_cached(&sql)?;
    match table {
        Table::Profiles => stmt.execute(params![row.key, row.position, body])?,
        Table::Windows => stmt.execute(params![row.key, row.position, body, row.profile_id()])?,
        Table::Tabs | Table::Groups | Table::Splits => stmt.execute(params![
            row.key,
            row.position,
            body,
            row.profile_id(),
            row.window_id()
        ])?,
    };
    Ok(())
}

fn upsert(tx: &Transaction<'_>, table: Table, record: &Record, origin: u64) -> Result<Moved> {
    let row = Row {
        key: record.id.clone(),
        position: created_position(origin),
        body: record.body.clone(),
    };
    put_row(tx, table, &row, false)?;
    Ok(Moved::Applied)
}

fn remove(tx: &Transaction<'_>, table: Table, id: &str) -> Result<()> {
    tx.prepare_cached(&format!("DELETE FROM {} WHERE key = ?1", table.name()))?
        .execute([id])?;
    Ok(())
}

fn set_meta(tx: &Transaction<'_>, key: &MetaKey, value: Option<&Value>, origin: u64) -> Result<()> {
    let Some(value) = value else {
        tx.prepare_cached("DELETE FROM slots WHERE name = ?1")?
            .execute([key.as_str()])?;
        return Ok(());
    };
    tx.prepare_cached(
        "INSERT INTO slots (name, position, kind, explicit) VALUES (?1, ?2, 'meta', 1) ON CONFLICT(name) DO NOTHING",
    )?
    .execute(params![key.as_str(), created_position(origin)])?;
    tx.prepare_cached(
        "INSERT INTO meta (key, body) VALUES (?1, ?2) ON CONFLICT(key) DO UPDATE SET body = excluded.body",
    )?
    .execute(params![key.as_str(), text("meta", value)?])?;
    Ok(())
}

fn apply_one(tx: &Transaction<'_>, delta: &Delta, origin: u64) -> Result<Moved> {
    match delta {
        Delta::UpsertTab(record) => upsert(tx, Table::Tabs, record, origin),
        Delta::UpsertGroup(record) => upsert(tx, Table::Groups, record, origin),
        Delta::UpdateWindow(record) => upsert(tx, Table::Windows, record, origin),
        Delta::UpsertRow { table, record } => upsert(tx, table.table(), record, origin),
        Delta::RemoveGroup { id } => remove(tx, Table::Groups, id).map(|()| Moved::Applied),
        Delta::RemoveWindow { id } => remove(tx, Table::Windows, id).map(|()| Moved::Applied),
        Delta::RemoveRow { table, id } => remove(tx, table.table(), id).map(|()| Moved::Applied),
        Delta::SetMeta { key, value } => {
            set_meta(tx, key, value.as_ref(), origin).map(|()| Moved::Applied)
        }
        Delta::FullCheckpoint(snapshot) => replace_all(tx, snapshot).map(|()| Moved::Applied),
        Delta::RemoveTab { id } => {
            remove(tx, Table::Tabs, id)?;
            let mut lists = Lists::load(tx, &[])?;
            lists.layout.remove_tab(id);
            lists.save(tx)?;
            detach_from_splits(tx, std::slice::from_ref(id), None)?;
            Ok(Moved::Applied)
        }
        Delta::MoveTab { id, window, index } => {
            let mut lists = Lists::load(tx, std::slice::from_ref(id))?;
            let moved = lists.layout.move_tab(id, window, *index);
            if moved == Moved::Applied {
                lists.save(tx)?;
                detach_from_splits(tx, std::slice::from_ref(id), Some(window))?;
            }
            Ok(moved)
        }
        Delta::MoveGroupToWindow { group, window } => {
            let members = group_members(tx, group)?;
            let mut lists = Lists::load(tx, &members)?;
            let home = lists
                .layout
                .groups
                .iter()
                .find(|g| &g.id == group)
                .and_then(|g| g.window.clone());
            let moved = lists.layout.move_group(group, window);
            if moved == Moved::Applied {
                lists.save(tx)?;
                if home.as_deref() != Some(window.as_str()) {
                    detach_from_splits(tx, &members, Some(window))?;
                }
            }
            Ok(moved)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mailbox::Mailbox;
    use serde_json::json;

    fn row<'a>(snapshot: &'a Snapshot, table: Table, key: &str) -> Option<&'a Row> {
        snapshot.table(table).iter().find(|row| row.key == key)
    }

    #[test]
    fn load_full_reads_every_table_from_one_snapshot() -> Result<()> {
        let dir = tempfile::tempdir().map_err(|e| StorageError::io("tempdir", e))?;
        let path = dir.path().join("session.db");
        let doc = json!({
            "windows": [
                {"id": "w1", "profileId": "p", "tabIds": ["a", "b"]},
                {"id": "w2", "profileId": "p", "tabIds": []}
            ],
            "tabs": [
                {"id": "a", "windowId": "w1", "profileId": "p"},
                {"id": "b", "windowId": "w1", "profileId": "p"}
            ],
            "groups": [
                {"id": "g", "windowId": "w1", "profileId": "p", "tabIds": ["a", "b"]}
            ]
        });
        let Value::Object(doc) = doc else {
            return Err(StorageError::LegacyShape);
        };
        let mut reader = Store::open(&path)?;
        reader.import(&Snapshot::from_document(&doc))?;
        let before = reader.load_full()?;
        let mut writer = Store::open(&path)?;
        let mut mailbox: Mailbox<Delta> = Mailbox::new(writer.applied_seq()?, 4);
        let mut moved = false;
        let snapshot = reader.load_full_between(&mut |table| {
            if table == Table::Windows && !moved {
                moved = true;
                let _ = mailbox.push(Delta::MoveGroupToWindow {
                    group: "g".into(),
                    window: "w2".into(),
                });
                writer.apply_batch(&mailbox.drain())?;
            }
            Ok(())
        })?;
        assert!(moved);
        assert_eq!(snapshot, before);
        let group = row(&snapshot, Table::Groups, "g").map(Row::window_id);
        let tab = row(&snapshot, Table::Tabs, "a").map(Row::window_id);
        let listed = snapshot
            .table(Table::Windows)
            .iter()
            .find(|w| w.tab_ids().iter().any(|t| t == "a"))
            .map(|w| w.key.as_str());
        assert_eq!(group, Some(listed));
        assert_eq!(tab, Some(listed));
        assert_ne!(reader.load_full()?, before);
        Ok(())
    }
}
