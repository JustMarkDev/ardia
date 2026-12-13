use rusqlite::types::ValueRef;
use rusqlite::{Connection, Transaction, params};

use super::{Kind, Written};
use crate::error::StoreResult;

const CURSORED_TABLES: [(&str, &str); 4] = [
    ("tabs", "id"),
    ("tab_state", "id"),
    ("visits", "id"),
    ("preferences", "key"),
];

struct Digest(u128);

impl Digest {
    const OFFSET: u128 = 0x6c62_272e_07bb_0142_62b8_2175_6295_c58d;
    const PRIME: u128 = 0x0000_0000_0100_0000_0000_0000_0000_013b;

    fn new() -> Self {
        Self(Self::OFFSET)
    }

    fn bytes(&mut self, bytes: &[u8]) {
        for byte in bytes {
            self.0 ^= u128::from(*byte);
            self.0 = self.0.wrapping_mul(Self::PRIME);
        }
    }

    fn sized(&mut self, bytes: &[u8]) {
        self.bytes(&u64::try_from(bytes.len()).unwrap_or(u64::MAX).to_le_bytes());
        self.bytes(bytes);
    }

    fn value(&mut self, value: ValueRef<'_>) {
        match value {
            ValueRef::Null => self.bytes(&[0]),
            ValueRef::Integer(n) => {
                self.bytes(&[1]);
                self.bytes(&n.to_le_bytes());
            }
            ValueRef::Real(r) => {
                self.bytes(&[2]);
                self.bytes(&r.to_bits().to_le_bytes());
            }
            ValueRef::Text(text) => {
                self.bytes(&[3]);
                self.sized(text);
            }
            ValueRef::Blob(blob) => {
                self.bytes(&[4]);
                self.sized(blob);
            }
        }
    }

    fn hex(&self) -> String {
        format!("{:032x}", self.0)
    }
}

pub(super) fn source_fingerprint(conn: &Connection) -> String {
    let mut digest = Digest::new();
    let version: i64 = conn
        .query_row("PRAGMA user_version", [], |row| row.get(0))
        .unwrap_or(-1);
    digest.bytes(&version.to_le_bytes());
    for (table, order) in CURSORED_TABLES {
        digest.sized(table.as_bytes());
        let Ok(mut statement) = conn.prepare(&format!("SELECT * FROM {table} ORDER BY {order}"))
        else {
            digest.bytes(b"absent");
            continue;
        };
        let width = statement.column_count();
        let Ok(mut rows) = statement.query([]) else {
            digest.bytes(b"unread");
            continue;
        };
        loop {
            match rows.next() {
                Ok(Some(row)) => {
                    digest.bytes(b"row");
                    for column in 0..width {
                        match row.get_ref(column) {
                            Ok(value) => digest.value(value),
                            Err(_) => digest.bytes(b"cell"),
                        }
                    }
                }
                Ok(None) => break,
                Err(_) => {
                    digest.bytes(b"broken");
                    break;
                }
            }
        }
    }
    digest.hex()
}

pub(super) fn row_digest(conn: &Connection, kind: Kind, key: &str) -> StoreResult<Option<String>> {
    let Some(bound) = kind.bind(key) else {
        return Ok(None);
    };
    let (table, column) = kind.table();
    let mut statement =
        conn.prepare_cached(&format!("SELECT * FROM {table} WHERE {column} = ?1"))?;
    let width = statement.column_count();
    let mut rows = statement.query(params![bound])?;
    let Some(row) = rows.next()? else {
        return Ok(None);
    };
    let mut digest = Digest::new();
    for column in 0..width {
        digest.value(row.get_ref(column)?);
    }
    Ok(Some(digest.hex()))
}

pub(super) fn written(
    tx: &Transaction<'_>,
    kind: Kind,
    key: String,
) -> StoreResult<Option<Written>> {
    Ok(row_digest(tx, kind, &key)?.map(|digest| Written {
        kind,
        key,
        digest,
        prior: None,
    }))
}
