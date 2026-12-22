use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use parking_lot::Mutex;
use rusqlite::Connection;

use super::Writer;
use crate::error::{StoreError, StoreResult};

const TABLES: &str = "PRAGMA foreign_keys = ON; \
     CREATE TABLE seen (n INTEGER NOT NULL) STRICT; \
     CREATE TABLE child (id TEXT NOT NULL REFERENCES parent(id)) STRICT; \
     CREATE TABLE parent (id TEXT PRIMARY KEY NOT NULL, v INTEGER) STRICT;";

type Step = fn(&rusqlite::Transaction<'_>) -> StoreResult<()>;

fn writer_on(conn: Connection) -> (Writer, Arc<Mutex<Vec<StoreError>>>) {
    let reported = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&reported);
    let on_error = Arc::new(move |error: &StoreError| sink.lock().push(error.clone()));
    (Writer::spawn(conn, on_error).unwrap(), reported)
}

fn writer() -> (Writer, Arc<Mutex<Vec<StoreError>>>) {
    let conn = Connection::open_in_memory().unwrap();
    conn.execute_batch(TABLES).unwrap();
    writer_on(conn)
}

fn insert(writer: &Writer, n: i64) {
    writer
        .enqueue(move |tx| {
            tx.execute("INSERT INTO seen (n) VALUES (?1)", [n])?;
            Ok(())
        })
        .unwrap();
}

fn insert_after(writer: &Writer, n: i64, failures: usize, error: StoreError) {
    let tries = AtomicUsize::new(0);
    writer
        .enqueue(move |tx| {
            if tries.fetch_add(1, Ordering::Relaxed) < failures {
                return Err(error.clone());
            }
            tx.execute("INSERT INTO seen (n) VALUES (?1)", [n])?;
            Ok(())
        })
        .unwrap();
}

fn seen(writer: &Writer) -> Vec<i64> {
    writer
        .call(|conn| {
            let mut statement = conn.prepare("SELECT n FROM seen ORDER BY rowid")?;
            let rows = statement.query_map([], |row| row.get(0))?;
            Ok(rows.collect::<Result<Vec<i64>, _>>()?)
        })
        .unwrap()
}

fn flush_until_saved(writer: &Writer) {
    assert!(
        (0..20).any(|_| writer.flush().is_ok()),
        "a write still blocks the others"
    );
}

#[test]
fn a_write_that_can_never_succeed_is_reported_by_kind_and_the_others_are_saved() {
    let never: [(&str, Step); 6] = [
        ("a missing value", |tx| {
            tx.execute("INSERT INTO seen (n) VALUES (NULL)", [])?;
            Ok(())
        }),
        ("a value of the wrong type", |tx| {
            tx.execute("INSERT INTO seen (n) VALUES ('secret text')", [])?;
            Ok(())
        }),
        ("a row whose parent is gone", |tx| {
            tx.execute("INSERT INTO child (id) VALUES ('gone')", [])?;
            Ok(())
        }),
        ("a row that has to exist", |tx| {
            tx.query_row("SELECT id FROM parent WHERE id = 'gone'", [], |_| Ok(()))?;
            Ok(())
        }),
        ("a refused value", |_| Err(StoreError::Invalid("url"))),
        ("a value over its limit", |_| {
            Err(StoreError::TooLarge {
                field: "title",
                limit: 1,
            })
        }),
    ];
    for (what, step) in never {
        let (writer, reported) = writer();
        insert(&writer, 1);
        writer.enqueue(step).unwrap();
        insert(&writer, 2);
        flush_until_saved(&writer);
        assert_eq!(seen(&writer), [1, 2], "{what}");
        insert(&writer, 3);
        assert_eq!(writer.flush(), Ok(()), "{what}");
        assert_eq!(seen(&writer), [1, 2, 3], "{what}");
        let reported = reported.lock();
        assert_eq!(reported.len(), 1, "{what}: {reported:?}");
        assert!(!format!("{reported:?}").contains("secret"), "{what}");
    }
}

#[test]
fn a_write_that_may_still_succeed_is_kept_with_the_ones_after_it_in_order() {
    let passing = [
        StoreError::Busy,
        StoreError::Full,
        StoreError::Corrupt,
        StoreError::ProtectedDataUnavailable,
        StoreError::Io(std::io::ErrorKind::Other),
        StoreError::Sqlite(rusqlite::ffi::SQLITE_READONLY),
        StoreError::Sqlite(rusqlite::ffi::SQLITE_NOMEM),
        StoreError::Sqlite(rusqlite::ffi::SQLITE_ERROR),
    ];
    for error in passing {
        let (writer, _) = writer();
        insert(&writer, 1);
        insert_after(&writer, 2, 6, error.clone());
        insert(&writer, 3);
        assert_eq!(writer.flush(), Err(error.clone()));
        flush_until_saved(&writer);
        assert_eq!(seen(&writer), [1, 2, 3], "{error:?}");
    }
}

#[test]
fn writes_wait_for_a_database_someone_else_holds() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("held.sqlite");
    let open = || {
        let conn = Connection::open(&path).unwrap();
        conn.busy_timeout(Duration::ZERO).unwrap();
        conn
    };
    let holder = open();
    holder.execute_batch("PRAGMA journal_mode = WAL").unwrap();
    holder.execute_batch(TABLES).unwrap();
    holder.execute_batch("BEGIN IMMEDIATE").unwrap();
    let (writer, _) = writer_on(open());
    insert(&writer, 1);
    insert(&writer, 2);
    assert_eq!(writer.flush(), Err(StoreError::Busy));
    holder.execute_batch("COMMIT").unwrap();
    flush_until_saved(&writer);
    assert_eq!(seen(&writer), [1, 2]);
}

#[test]
fn a_panic_in_one_write_or_job_leaves_the_writer_saving() {
    let (writer, reported) = writer();
    insert(&writer, 1);
    writer.enqueue(|_| panic!("a write")).unwrap();
    insert(&writer, 2);
    let _ = writer.flush();
    assert!(
        writer
            .run(|_| -> StoreResult<()> { panic!("a transaction") })
            .is_err()
    );
    writer.post(|_| panic!("a job"));
    insert(&writer, 3);
    assert_eq!(writer.flush(), Ok(()));
    assert_eq!(seen(&writer), [1, 2, 3]);
    assert_eq!(reported.lock().len(), 2);
    assert_eq!(writer.close(), Ok(()));
}

#[test]
fn a_transaction_that_panics_is_rolled_back() {
    let (writer, _) = writer();
    let answer = writer.run(|tx| -> StoreResult<()> {
        tx.execute("INSERT INTO seen (n) VALUES (1)", [])?;
        panic!("half way")
    });
    assert!(answer.is_err());
    insert(&writer, 2);
    assert_eq!(writer.flush(), Ok(()));
    assert_eq!(seen(&writer), [2]);
}

#[test]
fn the_newer_of_two_writes_to_one_row_wins() {
    let set = |writer: &Writer, v: i64, failures: usize| {
        let tries = AtomicUsize::new(0);
        writer
            .enqueue(move |tx| {
                if tries.fetch_add(1, Ordering::Relaxed) < failures {
                    return Err(StoreError::Full);
                }
                tx.execute(
                    "INSERT INTO parent (id, v) VALUES ('row', ?1) ON CONFLICT(id) DO UPDATE SET v = excluded.v",
                    [v],
                )?;
                Ok(())
            })
            .unwrap();
    };
    let (writer, _) = writer();
    set(&writer, 1, 5);
    writer.enqueue(|_| Err(StoreError::Invalid("url"))).unwrap();
    set(&writer, 2, 0);
    flush_until_saved(&writer);
    let v: i64 = writer
        .call(|conn| Ok(conn.query_row("SELECT v FROM parent WHERE id = 'row'", [], |r| r.get(0))?))
        .unwrap();
    assert_eq!(v, 2);
}

#[test]
fn closing_saves_everything_but_the_write_that_can_never_succeed() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("closing.sqlite");
    let conn = Connection::open(&path).unwrap();
    conn.execute_batch(TABLES).unwrap();
    let (writer, _) = writer_on(conn);
    writer.post(|_| std::thread::sleep(Duration::from_millis(50)));
    insert(&writer, 1);
    writer.enqueue(|_| Err(StoreError::Invalid("url"))).unwrap();
    insert(&writer, 2);
    assert_eq!(writer.close(), Ok(()));
    let saved: i64 = Connection::open(&path)
        .unwrap()
        .query_row("SELECT count(*) FROM seen", [], |row| row.get(0))
        .unwrap();
    assert_eq!(saved, 2);
}

#[test]
fn every_mix_of_four_writes_saves_all_that_can_be_saved_in_order() {
    for mix in 0..81_usize {
        let (writer, _) = writer();
        let mut expected = Vec::new();
        for place in 0..4_u32 {
            let n = i64::from(place);
            match mix / 3_usize.pow(place) % 3 {
                0 => insert(&writer, n),
                1 => insert_after(&writer, n, 2, StoreError::Full),
                _ => {
                    writer.enqueue(|_| Err(StoreError::Invalid("url"))).unwrap();
                    continue;
                }
            }
            expected.push(n);
        }
        flush_until_saved(&writer);
        assert_eq!(seen(&writer), expected, "mix {mix}");
    }
}
