use std::time::Duration;

use ardia_fs::durable::Ended;
use ardia_state::BrowserStore;
use ardia_state::settled::Settled;

use super::AppCoordinator;

#[cfg(test)]
mod tests;

const SAVE_LIMIT: Duration = Duration::from_secs(2);
const LEFT_FOR_THE_REST: Duration = Duration::from_secs(1);

pub(crate) fn finish_session(store: &BrowserStore) -> bool {
    store.flush_before_quit(SAVE_LIMIT)
}

pub(super) fn finish(store: &BrowserStore) -> bool {
    let session = finish_session(store);
    let state_files = ardia_fs::durable::flush(SAVE_LIMIT);
    session && state_files
}

fn start(store: &BrowserStore) -> bool {
    let session = store.flush_before_quit(Duration::ZERO);
    let state_files = ardia_fs::durable::flush(Duration::ZERO);
    session && state_files
}

fn finish_or_warn(store: &BrowserStore) {
    if !finish(store) {
        log::warn!("the session didn't finish saving before quitting");
    }
}

pub(super) fn then_answer(app: &AppCoordinator, id: u64) {
    if start(&app.store) {
        return app.answer_saved_quit(id);
    }
    let store = app.store.clone();
    let me = app.weak();
    let waiting =
        crate::counted::thread_under("ardia-quit-save", crate::counted::token(), move || {
            finish_or_warn(&store);
            if let Some(app) = me.upgrade() {
                app.post(move |app| app.answer_saved_quit(id));
            }
        });
    if let Err(problem) = waiting {
        log::warn!("the quit waits for the session on the main thread: {problem}");
        finish_or_warn(&app.store);
        app.answer_saved_quit(id);
    }
}

pub(crate) fn end_state_files_by(app: &AppCoordinator, deadline: std::time::Instant) -> Settled {
    let Some(folder) = app.config.data_dir.as_deref() else {
        return Settled::DONE;
    };
    let ended = ardia_fs::durable::end_folder_by(folder, deadline - LEFT_FOR_THE_REST);
    Settled::of(ended != Ended::StillWriting, ended == Ended::Saved)
}
