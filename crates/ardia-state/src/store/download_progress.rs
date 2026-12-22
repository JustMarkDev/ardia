use super::*;

pub(super) fn only_progressed(changes: &ChangeSet) -> bool {
    changes.topics.intersects(Topics::DOWNLOADS) && !changes.persists_downloads()
}

impl Shared {
    pub(super) fn download_progress(&self) -> u64 {
        self.published.latest().download_progress
    }

    pub(super) fn promote_download_progress(&self, queue: &mut SaveQueue) {
        if !queue.abandoned && self.download_progress() > queue.download_progress_saved {
            queue.dirty.downloads = true;
        }
    }

    pub(super) fn begin_shutdown(&self, queue: &mut SaveQueue) {
        self.promote_download_progress(queue);
        queue.shutdown = true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::downloads::Download;
    use crate::persistence::documents::DOWNLOADS;
    use crate::persistence::session::LoadOptions;
    use std::sync::mpsc;

    type Gate = Arc<Mutex<Option<(mpsc::Sender<()>, mpsc::Receiver<()>)>>>;

    fn upsert(id: &str, received: f64) -> Action {
        let download: Download = serde_json::from_value(serde_json::json!({
            "id": id,
            "url": format!("https://dl.example/{id}.zip"),
            "path": format!("/tmp/{id}.zip"),
            "state": "downloading",
            "received": received,
            "total": 1_000_000.0,
        }))
        .unwrap();
        Action::UpsertDownload {
            download: Box::new(download),
        }
    }

    fn saved_received(dir: &std::path::Path, id: &str) -> f64 {
        let text = std::fs::read_to_string(dir.join(DOWNLOADS)).unwrap();
        let doc: serde_json::Value = serde_json::from_str(&text).unwrap();
        doc["downloads"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["id"] == id)
            .and_then(|row| row["received"].as_f64())
            .unwrap()
    }

    #[test]
    fn a_tick_the_save_thread_already_read_is_not_written_again_at_quit() {
        let dir = tempfile::tempdir().unwrap();
        let (store, _) =
            BrowserStore::open(DataDir::new(dir.path()), LoadOptions::default()).unwrap();
        store.dispatch(upsert("live", 1.0)).unwrap();
        assert!(store.flush(Duration::from_secs(10)));
        store.hold_saves();
        store.dispatch(upsert("other", 1.0)).unwrap();
        store.dispatch(upsert("live", 2.0)).unwrap();
        store.release_saves();
        assert!(store.flush(Duration::from_secs(10)));
        assert_eq!(saved_received(dir.path(), "live"), 2.0);
        let written = store.download_history_writes();
        assert!(store.flush_before_quit(Duration::from_secs(10)));
        assert_eq!(store.download_history_writes(), written);
    }

    #[test]
    fn a_tick_still_committing_during_a_save_is_written_at_quit() {
        let dir = tempfile::tempdir().unwrap();
        let (store, _) =
            BrowserStore::open(DataDir::new(dir.path()), LoadOptions::default()).unwrap();
        let store = Arc::new(store);
        store.dispatch(upsert("live", 1.0)).unwrap();
        assert!(store.flush(Duration::from_secs(10)));
        let gate: Gate = Arc::default();
        let armed = Arc::clone(&gate);
        store.on_commit(move |_| {
            let held = armed.lock().take();
            if let Some((entered, resume)) = held {
                let _ = entered.send(());
                let _ = resume.recv();
            }
        });
        store.hold_saves();
        store.dispatch(upsert("other", 1.0)).unwrap();
        let (entered_tx, entered_rx) = mpsc::channel();
        let (resume_tx, resume_rx) = mpsc::channel();
        *gate.lock() = Some((entered_tx, resume_rx));
        let ticking = Arc::clone(&store);
        let tick = std::thread::spawn(move || ticking.dispatch(upsert("live", 2.0)).map(|_| ()));
        entered_rx.recv_timeout(Duration::from_secs(10)).unwrap();
        store.release_saves();
        let saved = store.flush(Duration::from_secs(30));
        let during = saved_received(dir.path(), "live");
        drop(resume_tx);
        tick.join().unwrap().unwrap();
        assert!(saved, "the save waited for the commit to end");
        assert_eq!(during, 1.0);
        assert!(store.flush_before_quit(Duration::from_secs(10)));
        assert_eq!(saved_received(dir.path(), "live"), 2.0);
    }
}
