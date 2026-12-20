use std::fs::OpenOptions;
use std::path::Path;
use std::sync::Arc;

use ardia_ui::host::UpdateChannel;
use ardia_update_core::SHA256_BYTES;
use parking_lot::Mutex;

use crate::net::Transport;
use crate::updater::lifecycle::{Gate, staged_for};
use crate::windows_updates::{Failure, fetch_signed_file};

use crate::platform::update_worker as platform;

pub(crate) use platform::WorkerActivity;

#[cfg(unix)]
#[path = "desktop_update_worker/unix.rs"]
mod permissions;
#[cfg(not(unix))]
#[path = "desktop_update_worker/non_unix.rs"]
mod permissions;

pub(crate) fn prune_entries(
    root: &Path,
    keep: Option<&Path>,
    directories: bool,
    ours: impl Fn(&str) -> bool,
) {
    let Ok(entries) = std::fs::read_dir(root) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let matches = entry.file_name().to_str().is_some_and(&ours);
        let right_kind = entry.file_type().is_ok_and(|kind| {
            if directories {
                kind.is_dir()
            } else {
                kind.is_file()
            }
        });
        if matches && right_kind && !keep.is_some_and(|keep| path == keep) {
            if directories {
                std::fs::remove_dir_all(path).ok();
            } else {
                std::fs::remove_file(path).ok();
            }
        }
    }
}

pub(crate) struct SignedAsset<'a> {
    pub(crate) url: &'a str,
    pub(crate) bytes: u64,
    pub(crate) sha256: &'a [u8; SHA256_BYTES],
    pub(crate) follows_redirects: bool,
}

impl<'a> SignedAsset<'a> {
    pub(crate) fn new(
        url: &'a str,
        bytes: u64,
        sha256: &'a [u8; SHA256_BYTES],
        follows_redirects: bool,
    ) -> Self {
        Self {
            url,
            bytes,
            sha256,
            follows_redirects,
        }
    }
}

pub(crate) fn download_signed(
    transport: &dyn Transport,
    asset: &SignedAsset<'_>,
    partial: &Path,
    destination: &Path,
    progress: &mut dyn FnMut(u64, u64),
) -> Result<(), Failure> {
    let io = |error: std::io::Error| Failure::Download(error.to_string());
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    permissions::restrict_permissions(&mut options);
    let mut file = options.open(partial).map_err(io)?;
    let finished = fetch_signed_file(
        transport,
        asset.follows_redirects,
        asset.url,
        asset.bytes,
        asset.sha256,
        &mut file,
        progress,
    );
    drop(file);
    if let Err(failure) = finished.and_then(|()| std::fs::rename(partial, destination).map_err(io))
    {
        std::fs::remove_file(partial).ok();
        return Err(failure);
    }
    Ok(())
}

pub(crate) struct WorkerState<R> {
    pub(crate) gate: Gate,
    pub(crate) ready: Option<(UpdateChannel, R)>,
}

impl<R> Default for WorkerState<R> {
    fn default() -> Self {
        Self {
            gate: Gate::default(),
            ready: None,
        }
    }
}

struct SettlesOnDrop<R> {
    worker: UpdateWorker<R>,
    session: u64,
}

impl<R> Drop for SettlesOnDrop<R> {
    fn drop(&mut self) {
        self.worker.0.lock().gate.settle_check(self.session);
    }
}

pub(crate) struct UpdateWorker<R>(pub(crate) Arc<Mutex<WorkerState<R>>>);

impl<R> Clone for UpdateWorker<R> {
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}

impl<R> Default for UpdateWorker<R> {
    fn default() -> Self {
        Self(Arc::default())
    }
}

impl<R> UpdateWorker<R> {
    pub(crate) fn busy(&self) -> bool {
        self.0.lock().gate.active != WorkerActivity::Idle
    }

    pub(crate) fn active_session(&self) -> Option<u64> {
        self.0.lock().gate.checking_session()
    }

    pub(crate) fn current_session(&self) -> u64 {
        self.0.lock().gate.session
    }

    pub(crate) fn ready(&self, channel: UpdateChannel) -> Option<R>
    where
        R: Clone,
    {
        staged_for(&self.0.lock().ready, channel)
    }

    pub(crate) fn forget_ready(&self, forget: impl FnOnce(UpdateChannel, &R) -> bool) {
        self.0
            .lock()
            .ready
            .take_if(|(channel, ready)| forget(*channel, ready));
    }

    pub(crate) fn start_session(
        &self,
        thread: &'static str,
        failure: &'static str,
        run: impl FnOnce(u64) + Send + 'static,
    ) -> Option<u64>
    where
        R: Send + 'static,
    {
        self.start_session_with(failure, run, |job| {
            crate::counted::utility_under(thread, crate::counted::token(), job)
        })
    }

    fn start_session_with(
        &self,
        failure: &'static str,
        run: impl FnOnce(u64) + Send + 'static,
        spawn: impl FnOnce(Box<dyn FnOnce() + Send>) -> std::io::Result<()>,
    ) -> Option<u64>
    where
        R: Send + 'static,
    {
        let session = self.0.lock().gate.admit_check()?;
        if let Err(problem) = spawn(Box::new(move || run(session))) {
            log::warn!("[updater] {failure}: {problem}");
            self.0.lock().gate.unspawned_check(session);
            return None;
        }
        Some(session)
    }

    pub(crate) fn begin<V>(
        &self,
        thread: &'static str,
        failure: &'static str,
        run: impl FnOnce() -> V + Send + 'static,
        update: impl FnOnce(&V, &mut Option<(UpdateChannel, R)>) + Send + 'static,
        finish: impl FnOnce(u64, V) + Send + 'static,
    ) -> Option<u64>
    where
        R: Send + 'static,
        V: Send + 'static,
    {
        self.start_session(thread, failure, self.settled(run, update, finish))
    }

    fn settled<V>(
        &self,
        run: impl FnOnce() -> V + Send + 'static,
        update: impl FnOnce(&V, &mut Option<(UpdateChannel, R)>) + Send + 'static,
        finish: impl FnOnce(u64, V) + Send + 'static,
    ) -> impl FnOnce(u64) + Send + 'static
    where
        R: Send + 'static,
        V: Send + 'static,
    {
        let worker = self.clone();
        move |session| {
            let settles = SettlesOnDrop {
                worker: worker.clone(),
                session,
            };
            let value = run();
            {
                let mut state = worker.0.lock();
                state.gate.settle_check(session);
                update(&value, &mut state.ready);
            }
            drop(settles);
            finish(session, value);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run_here(job: Box<dyn FnOnce() + Send>) -> std::io::Result<()> {
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(job)).ok();
        Ok(())
    }

    #[test]
    fn a_check_that_panics_leaves_the_worker_idle_and_its_staged_update_in_place() {
        let worker: UpdateWorker<String> = UpdateWorker::default();
        let staged = worker.settled(
            || "staged".to_owned(),
            |value, slot| *slot = Some((UpdateChannel::Nightly, value.clone())),
            |_, _| {},
        );
        let first = worker
            .start_session_with("first", staged, run_here)
            .expect("first check admitted");
        let panics = worker.settled(
            || -> String { panic!("the check crashed") },
            |_, slot| *slot = None,
            |_, _| unreachable!("a crashed check never finishes"),
        );
        let crashed = worker
            .start_session_with("crashing", panics, run_here)
            .expect("crashing check admitted");
        assert_ne!(crashed, first);
        assert!(!worker.busy(), "a crashed check must not wedge the worker");
        assert_eq!(worker.active_session(), None);
        assert_eq!(worker.current_session(), crashed);
        assert_eq!(
            worker.ready(UpdateChannel::Nightly).as_deref(),
            Some("staged")
        );
        let next = worker.start_session_with("next", |_| {}, |_| Ok(()));
        assert_eq!(next, Some(crashed.wrapping_add(1)));
    }

    #[test]
    fn failed_session_spawn_restores_previous_session_id() {
        let worker: UpdateWorker<String> = UpdateWorker::default();
        let (done_tx, done_rx) = std::sync::mpsc::channel();
        let session_a = worker
            .begin(
                "test-check-a",
                "failed to start test check a",
                || "ready".to_owned(),
                |value, slot| *slot = Some((UpdateChannel::Stable, value.clone())),
                move |session, _| {
                    let _ = done_tx.send(session);
                },
            )
            .expect("session A started");
        assert_eq!(done_rx.recv().unwrap(), session_a);
        assert!(!worker.busy());
        assert_eq!(worker.current_session(), session_a);

        let failed = worker.start_session_with(
            "failed to start test check b",
            |_| {},
            |_| Err(std::io::Error::other("thread limit")),
        );
        assert_eq!(failed, None);
        assert!(!worker.busy());
        assert_eq!(worker.active_session(), None);
        assert_eq!(worker.current_session(), session_a);

        let (done_c_tx, done_c_rx) = std::sync::mpsc::channel();
        let session_c = worker
            .begin(
                "test-check-c",
                "failed to start test check c",
                || "ready-c".to_owned(),
                |value, slot| *slot = Some((UpdateChannel::Stable, value.clone())),
                move |session, _| {
                    let _ = done_c_tx.send(session);
                },
            )
            .expect("session C started");
        assert_eq!(done_c_rx.recv().unwrap(), session_c);
        assert_ne!(session_c, session_a);
        assert_eq!(worker.current_session(), session_c);
    }

    #[test]
    fn install_job_preserves_check_session_id_and_blocks_concurrent_checks() {
        let worker: UpdateWorker<String> = UpdateWorker::default();
        let (done_tx, done_rx) = std::sync::mpsc::channel();
        let session_a = worker
            .begin(
                "test-check-install",
                "failed to start test check",
                || "ready".to_owned(),
                |_, _| {},
                move |session, _| {
                    let _ = done_tx.send(session);
                },
            )
            .expect("session A started");
        assert_eq!(done_rx.recv().unwrap(), session_a);

        let (started_tx, started_rx) = std::sync::mpsc::channel();
        let (release_tx, release_rx) = std::sync::mpsc::channel();
        assert!(
            worker.start("test-install", "failed to start test install", move || {
                let _ = started_tx.send(());
                let _ = release_rx.recv();
            },)
        );
        started_rx.recv().unwrap();
        assert!(worker.busy());
        assert_eq!(worker.active_session(), None);
        assert_eq!(worker.current_session(), session_a);
        assert_eq!(worker.start_session("blocked", "blocked", |_| {}), None);

        let _ = release_tx.send(());
        worker.finish_install();
        assert!(!worker.busy());
        assert_eq!(worker.current_session(), session_a);

        assert!(!worker.start_install_with(
            "failed install spawn",
            || {},
            |_| Err(std::io::Error::other("thread limit")),
        ));
        assert!(!worker.busy());
        assert_eq!(worker.current_session(), session_a);
    }
}
