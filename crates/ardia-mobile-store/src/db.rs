use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use parking_lot::Mutex;
use rusqlite::{Connection, OpenFlags};

use crate::error::{StoreError, StoreResult};
use crate::schema::{self, Migrated};
use crate::writer::Writer;

const BUSY_TIMEOUT_MS: u32 = 5_000;
const JOURNAL_SIZE_LIMIT: i64 = 8 * 1024 * 1024;
const MAX_IDLE_READERS: usize = 4;
const PAGE_CACHE_KIB: i64 = 8000;
const MMAP_BYTES: i64 = 32 * 1024 * 1024;
pub const DATABASE_FILE: &str = "browser.sqlite";
const SIDE_FILES: [&str; 3] = ["", "-wal", "-shm"];

fn base_flags() -> OpenFlags {
    OpenFlags::SQLITE_OPEN_NO_MUTEX | OpenFlags::SQLITE_OPEN_URI
}

fn configure(conn: &Connection, read_only: bool) -> StoreResult<()> {
    conn.busy_timeout(std::time::Duration::from_millis(u64::from(BUSY_TIMEOUT_MS)))?;
    conn.execute_batch(&format!(
        "PRAGMA foreign_keys = ON; PRAGMA temp_store = MEMORY; PRAGMA cache_size = -{PAGE_CACHE_KIB}; PRAGMA mmap_size = {MMAP_BYTES};"
    ))?;
    if read_only {
        conn.execute_batch("PRAGMA query_only = ON")?;
    } else {
        let mode: String = conn.query_row("PRAGMA journal_mode = WAL", [], |row| row.get(0))?;
        if !mode.eq_ignore_ascii_case("wal") && !mode.eq_ignore_ascii_case("memory") {
            return Err(StoreError::Invalid("journal mode"));
        }
        conn.execute_batch(&format!(
            "PRAGMA synchronous = NORMAL; PRAGMA journal_size_limit = {JOURNAL_SIZE_LIMIT};"
        ))?;
    }
    Ok(())
}

fn classify_open_failure(path: &Path, error: StoreError) -> StoreError {
    if matches!(error, StoreError::Io(_) | StoreError::Sqlite(_))
        && let Err(io) = fs::File::open(path)
        && io.kind() == std::io::ErrorKind::PermissionDenied
    {
        return StoreError::ProtectedDataUnavailable;
    }
    error
}

pub(crate) fn open_writer(path: &Path) -> StoreResult<(Connection, Migrated)> {
    let flags = base_flags() | OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_CREATE;
    let opened = Connection::open_with_flags(path, flags)
        .map_err(StoreError::from)
        .and_then(|mut conn| {
            configure(&conn, false)?;
            let migrated = schema::migrate(&mut conn)?;
            Ok((conn, migrated))
        });
    opened.map_err(|error| classify_open_failure(path, error))
}

fn open_reader(path: &Path) -> StoreResult<Connection> {
    let flags = base_flags() | OpenFlags::SQLITE_OPEN_READ_ONLY;
    let conn = Connection::open_with_flags(path, flags)?;
    configure(&conn, true)?;
    Ok(conn)
}

pub(crate) fn quick_check(conn: &Connection) -> StoreResult<()> {
    let verdict: String = conn.query_row("PRAGMA quick_check", [], |row| row.get(0))?;
    if verdict == "ok" {
        Ok(())
    } else {
        Err(StoreError::Corrupt)
    }
}

pub fn set_aside_damaged(path: &Path, now_ms: i64) -> StoreResult<Vec<PathBuf>> {
    let mut moved = Vec::new();
    for suffix in SIDE_FILES {
        let mut from = path.as_os_str().to_owned();
        from.push(suffix);
        let from = PathBuf::from(from);
        if !from.exists() {
            continue;
        }
        let mut to = path.as_os_str().to_owned();
        to.push(format!(".damaged-{now_ms}{suffix}"));
        let to = PathBuf::from(to);
        fs::rename(&from, &to)?;
        moved.push(to);
    }
    Ok(moved)
}

pub struct Database {
    path: PathBuf,
    writer: Writer,
    readers: Mutex<Vec<Connection>>,
    pub migrated: Migrated,
}

impl Database {
    pub fn open(
        path: &Path,
        check: bool,
        on_error: Arc<dyn Fn(&StoreError) + Send + Sync>,
    ) -> StoreResult<Self> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let (conn, migrated) = open_writer(path)?;
        if check {
            quick_check(&conn)?;
        }
        Ok(Self {
            path: path.to_path_buf(),
            writer: Writer::spawn(conn, on_error)?,
            readers: Mutex::new(Vec::new()),
            migrated,
        })
    }

    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    #[must_use]
    pub fn writer(&self) -> &Writer {
        &self.writer
    }

    pub fn read<T>(&self, work: impl FnOnce(&Connection) -> StoreResult<T>) -> StoreResult<T> {
        if self.writer.is_closed() {
            return Err(StoreError::Closed);
        }
        let pooled = self.readers.lock().pop();
        let conn = match pooled {
            Some(conn) => conn,
            None => open_reader(&self.path)?,
        };
        let result = work(&conn);
        let mut readers = self.readers.lock();
        if readers.len() < MAX_IDLE_READERS
            && !self.writer.is_closed()
            && !matches!(result, Err(StoreError::Corrupt))
        {
            readers.push(conn);
        }
        result
    }

    pub fn write<T: Send + 'static>(
        &self,
        work: impl FnOnce(&rusqlite::Transaction<'_>) -> StoreResult<T> + Send + 'static,
    ) -> StoreResult<T> {
        self.writer.run(work)
    }

    pub fn trim_memory(&self) {
        self.readers.lock().clear();
        self.writer.post(|conn| {
            let _ = conn.execute_batch("PRAGMA shrink_memory");
        });
    }

    pub fn checkpoint(&self) -> StoreResult<()> {
        self.writer.flush()?;
        self.writer.call(|conn| {
            conn.execute_batch("PRAGMA wal_checkpoint(PASSIVE); PRAGMA incremental_vacuum(64);")?;
            Ok(())
        })
    }

    pub fn close(&self) -> StoreResult<()> {
        self.readers.lock().clear();
        self.writer.close()
    }
}
