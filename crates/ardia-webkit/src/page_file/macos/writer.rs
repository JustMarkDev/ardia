use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use objc2::rc::autoreleasepool;

use crate::downloads;
use crate::page_file::SAVING_SUFFIX;

fn write_file(
    bytes: &[u8],
    target: &Path,
    replacing: Option<downloads::FileIdentity>,
    source: Option<&str>,
) -> bool {
    let Some(folder) = target.parent() else {
        return false;
    };
    let staged = folder.join(format!(".{}{SAVING_SUFFIX}", uuid::Uuid::new_v4()));
    if std::fs::write(&staged, bytes).is_err() {
        let _ = std::fs::remove_file(&staged);
        return false;
    }
    downloads::mark_downloaded(&staged, source.unwrap_or_default(), None, source.is_none());
    let placed = downloads::place_checked(&staged, target, replacing, || {}, || {}).is_some();
    if !placed {
        let _ = std::fs::remove_file(&staged);
    }
    placed
}

pub fn write_file_in_background(
    bytes: Vec<u8>,
    target: PathBuf,
    allow_replace: bool,
    source: Option<String>,
    saved: Box<dyn FnOnce(bool) + Send>,
) {
    let token = crate::counted::token();
    let finish = Arc::new(Mutex::new(Some(saved)));
    let worker_finish = Arc::clone(&finish);
    let started = crate::counted::thread_under("webkit-save-page", token, move || {
        let ok = autoreleasepool(|_| {
            let replacing = allow_replace
                .then(|| downloads::identity(&target))
                .flatten();
            write_file(&bytes, &target, replacing, source.as_deref())
        });
        if let Some(saved) = worker_finish.lock().ok().and_then(|mut slot| slot.take()) {
            saved(ok);
        }
    });
    if let Err(problem) = started {
        log::warn!("[webkit] couldn't start save-page worker: {problem}");
        if let Some(saved) = finish.lock().ok().and_then(|mut slot| slot.take()) {
            saved(false);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;
    use std::time::Duration;

    use super::*;

    #[test]
    fn write_file_in_background_writes_off_caller_thread_and_reports_errors() {
        let dir = tempfile::tempdir().expect("tempdir");
        let target = dir.path().join("Saved.webarchive");
        let caller = std::thread::current().id();
        let (tx, rx) = mpsc::channel();
        write_file_in_background(
            b"hello-archive".to_vec(),
            target.clone(),
            true,
            Some("https://example.com/".into()),
            Box::new(move |ok| {
                let _ = tx.send((ok, std::thread::current().id()));
            }),
        );
        let (ok, worker) = rx
            .recv_timeout(Duration::from_secs(5))
            .expect("background write completed");
        assert!(ok);
        assert_ne!(worker, caller);
        assert_eq!(
            std::fs::read(&target).expect("written archive"),
            b"hello-archive"
        );

        let missing = dir.path().join("no-such-dir").join("Saved.webarchive");
        let (tx, rx) = mpsc::channel();
        write_file_in_background(
            b"hello-archive".to_vec(),
            missing,
            true,
            None,
            Box::new(move |ok| {
                let _ = tx.send((ok, std::thread::current().id()));
            }),
        );
        let (ok, worker) = rx
            .recv_timeout(Duration::from_secs(5))
            .expect("background write failure completed");
        assert!(!ok);
        assert_ne!(worker, caller);
    }
}
