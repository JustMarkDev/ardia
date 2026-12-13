use std::fs;
use std::path::Path;

use rusqlite::Connection;

use super::files::{
    Copied, Entry, clear_staging, copy_family, entry, family_stamp, modified_ms,
    read_settled_shares, write_settled_shares,
};
use super::read::{baseline_of, open_source, settled_shares};
use super::{
    BASELINE_MARKER, Baseline, EXPO_SCHEMA_VERSION, IMPORT_BATCHES, IMPORTED_RECEIPT,
    ImportOutcome, ImportReport, PROGRESS_MARKER, Progress, SEEN_MARKER, STAGING_PREFIX,
    baseline_json, forget_progress, remember_in, require_fresh_import, stream,
};
use crate::db::Database;
use crate::error::StoreResult;
use crate::settings::read_meta;

const MOST_MERGED_SHARES: usize = 20_000;
const LAST_NATIVE_ACTIVITY: &str = "SELECT max(at) FROM ( \
     SELECT max(created_ms) AS at FROM tabs \
     UNION ALL SELECT max(last_active_ms) FROM tabs \
     UNION ALL SELECT max(archived_at_ms) FROM tabs \
     UNION ALL SELECT max(visited_ms) FROM visits \
     UNION ALL SELECT max(updated_ms) FROM bookmarks \
     UNION ALL SELECT max(started_ms) FROM downloads \
     UNION ALL SELECT max(finished_ms) FROM downloads \
     UNION ALL SELECT max(applied_ms) FROM outbox_applied)";

fn remember(db: &Database, baseline: Option<&Baseline>, stamp: Option<String>) -> StoreResult<()> {
    let baseline = baseline.map(baseline_json).transpose()?;
    db.write(move |tx| remember_in(tx, baseline.as_deref(), stamp.as_deref()))
}

fn fallback_since(db: &Database, scratch: &Path) -> StoreResult<Option<Baseline>> {
    let native: Option<i64> =
        db.read(|conn| Ok(conn.query_row(LAST_NATIVE_ACTIVITY, [], |row| row.get(0))?))?;
    let receipt = modified_ms(&scratch.join(IMPORTED_RECEIPT));
    let floor = native.into_iter().chain(receipt).max();
    Ok(floor.map(|floor| Baseline {
        created: floor,
        visit_id: i64::MAX,
        visited: floor,
        preferences: None,
        tab_ids: None,
    }))
}

fn recovered(report: &ImportReport) -> bool {
    [
        report.tabs,
        report.archived,
        report.states,
        report.visits,
        report.settings,
    ]
    .iter()
    .any(|count| *count > 0)
}

fn merge_settled_shares(scratch: &Path, conn: &Connection) -> StoreResult<()> {
    let mut ids = read_settled_shares(scratch);
    ids.extend(settled_shares(conn));
    ids.sort();
    ids.dedup();
    ids.truncate(MOST_MERGED_SHARES);
    write_settled_shares(scratch, &ids)
}

fn recover_copy(
    db: &Database,
    source: &Path,
    staging: &Path,
    scratch: &Path,
    since: Option<Baseline>,
    stamp: Option<String>,
) -> StoreResult<ImportOutcome> {
    let copy = match copy_family(source, staging) {
        Ok(Copied::Copy(copy)) => copy,
        Ok(Copied::NotAFile) | Err(_) => {
            require_fresh_import(db)?;
            return Ok(ImportOutcome::AlreadyImported);
        }
    };
    let Ok((conn, version, _)) = open_source(&copy) else {
        require_fresh_import(db)?;
        return Ok(ImportOutcome::AlreadyImported);
    };
    if !(0..=EXPO_SCHEMA_VERSION).contains(&version) {
        require_fresh_import(db)?;
        remember(db, None, stamp)?;
        return Ok(ImportOutcome::AlreadyImported);
    }
    let since = if let Some(since) = since {
        since
    } else if let Some(since) = fallback_since(db, scratch)? {
        since
    } else {
        remember(db, Some(&baseline_of(&conn)), stamp)?;
        return Ok(ImportOutcome::AlreadyImported);
    };
    let report = stream(db, &conn, IMPORT_BATCHES, Some(since))?;
    merge_settled_shares(scratch, &conn)?;
    remember(db, Some(&baseline_of(&conn)), stamp)?;
    drop(conn);
    Ok(if recovered(&report) {
        ImportOutcome::Imported(report)
    } else {
        ImportOutcome::AlreadyImported
    })
}

pub(super) fn revisit(
    db: &Database,
    source: &Path,
    scratch: &Path,
    now_ms: i64,
) -> StoreResult<ImportOutcome> {
    let (saved, seen, baseline) = db.read(|conn| {
        Ok((
            read_meta(conn, PROGRESS_MARKER)?,
            read_meta(conn, SEEN_MARKER)?,
            read_meta(conn, BASELINE_MARKER)?,
        ))
    })?;
    let stamp = family_stamp(source);
    if saved.is_none() && stamp.is_some() && stamp == seen {
        return Ok(ImportOutcome::AlreadyImported);
    }
    if !matches!(entry(source), Ok(Entry::File)) {
        require_fresh_import(db)?;
        return Ok(ImportOutcome::AlreadyImported);
    }
    let saved_since = match saved.map(|json| serde_json::from_str::<Progress>(&json)) {
        Some(Ok(Progress {
            since: Some(since), ..
        })) => Some(since),
        Some(Ok(_) | Err(_)) => {
            db.write(forget_progress)?;
            None
        }
        None => None,
    };
    let baseline = baseline.and_then(|json| serde_json::from_str::<Baseline>(&json).ok());
    clear_staging(scratch);
    let staging = scratch.join(format!("{STAGING_PREFIX}{now_ms}"));
    let outcome = recover_copy(
        db,
        source,
        &staging,
        scratch,
        saved_since.or(baseline),
        stamp,
    );
    let _ = fs::remove_dir_all(&staging);
    outcome
}
