use super::*;

pub(super) fn save_dirty(
    dir: &DataDir,
    files: &mut SessionFiles,
    pin_guard: &mut PinGuard,
    revision: Option<u64>,
    state: &Arc<BrowserState>,
    dirty: Dirty,
    now: Millis,
) -> SaveOutcome {
    let mut failed = Dirty::default();
    let mut errors = Vec::new();
    let mut downloads_written = None;
    let mut pin_backup = PinBackupOutcome::None;
    let mut pin_backup_failed = false;
    let mut session_written = false;
    let mut note = |ok: Result<(), String>, flag: &mut bool| {
        if let Err(e) = ok {
            *flag = true;
            errors.push(e);
        }
    };
    if dirty.session {
        let unchanged = revision.is_some() && pin_guard.saved_revision == revision;
        let prepared = if unchanged {
            Ok(PinBackupOutcome::None)
        } else {
            pin_guard.prepare(dir, state, now)
        };
        match prepared {
            Ok(outcome) => {
                pin_backup = outcome;
                let json = state.session_json();
                match files.write_session(&json, now) {
                    Ok(wrote) => {
                        session_written = wrote;
                        if !unchanged {
                            pin_guard.commit(Arc::clone(state));
                            pin_guard.saved_revision = revision;
                        }
                        #[cfg(test)]
                        fence_tests::pause_before_daily_backup(dir.root());
                        note(
                            files
                                .write_daily_backup(&json, now)
                                .map_err(|e| format!("session backup: {e}")),
                            &mut failed.session,
                        );
                    }
                    Err(e) => note(Err(format!("session: {e}")), &mut failed.session),
                }
            }
            Err(e) => {
                pin_backup_failed = true;
                note(Err(format!("pin backup: {e}")), &mut failed.session);
            }
        }
    }
    if dirty.downloads {
        let kept = if files.downloads_aside {
            dir.keep_aside(documents::DOWNLOADS, now)
                .map(|_| files.downloads_aside = false)
        } else {
            Ok(())
        };
        note(
            kept.and_then(|_| documents::save_downloads(dir, &state.downloads))
                .map(|written| downloads_written = written)
                .map_err(|e| format!("downloads: {e}")),
            &mut failed.downloads,
        );
    }
    if dirty.bookmarks {
        note(
            documents::save_bookmarks(dir, state.bookmarks.iter().map(|(k, t)| (k, &**t)))
                .map(|_| ())
                .map_err(|e| format!("bookmarks: {e}")),
            &mut failed.bookmarks,
        );
    }
    if dirty.air_traffic {
        note(
            documents::save_air_traffic(dir, &state.air_traffic)
                .map(|_| ())
                .map_err(|e| format!("air traffic: {e}")),
            &mut failed.air_traffic,
        );
    }
    if dirty.typed_redirects {
        note(
            documents::save_typed_redirects(dir, &state.typed_redirects)
                .map(|_| ())
                .map_err(|e| format!("typed redirects: {e}")),
            &mut failed.typed_redirects,
        );
    }
    let error = (!errors.is_empty()).then(|| errors.join("; "));
    SaveOutcome {
        failed,
        error,
        downloads_written,
        pin_backup,
        pin_backup_failed,
        session_written,
    }
}
