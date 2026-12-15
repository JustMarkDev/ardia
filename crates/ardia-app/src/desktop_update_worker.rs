use std::fs::OpenOptions;
use std::path::Path;
use std::sync::Arc;

use ardia_ui::host::UpdateChannel;
use ardia_update_core::SHA256_BYTES;
use parking_lot::Mutex;

use crate::net::Transport;
use crate::windows_updates::{Failure, fetch_signed_file};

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
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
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

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum WorkerActivity {
    #[default]
    Idle,
    Checking,
    #[cfg(any(target_os = "linux", test))]
    Installing,
}

pub(crate) struct WorkerState<R, I = ()> {
    pub(crate) active: WorkerActivity,
    pub(crate) session: u64,
    #[cfg(target_os = "linux")]
    pub(crate) install: Option<I>,
    #[cfg(not(target_os = "linux"))]
    _install: std::marker::PhantomData<I>,
    pub(crate) ready: Option<(UpdateChannel, R)>,
}

impl<R, I> Default for WorkerState<R, I> {
    fn default() -> Self {
        Self {
            active: WorkerActivity::Idle,
            session: 0,
            #[cfg(target_os = "linux")]
            install: None,
            #[cfg(not(target_os = "linux"))]
            _install: std::marker::PhantomData,
            ready: None,
        }
    }
}

pub(crate) struct UpdateWorker<R, I = ()>(Arc<Mutex<WorkerState<R, I>>>);

impl<R, I> Clone for UpdateWorker<R, I> {
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}

impl<R, I> Default for UpdateWorker<R, I> {
    fn default() -> Self {
        Self(Arc::default())
    }
}

impl<R, I> UpdateWorker<R, I> {
    pub(crate) fn busy(&self) -> bool {
        self.0.lock().active != WorkerActivity::Idle
    }

    pub(crate) fn active_session(&self) -> Option<u64> {
        let state = self.0.lock();
        (state.active == WorkerActivity::Checking).then_some(state.session)
    }

    pub(crate) fn current_session(&self) -> u64 {
        self.0.lock().session
    }

    pub(crate) fn ready(&self, channel: UpdateChannel) -> Option<R>
    where
        R: Clone,
    {
        self.0
            .lock()
            .ready
            .as_ref()
            .filter(|(from, _)| *from == channel)
            .map(|(_, ready)| ready.clone())
    }

    pub(crate) fn forget_ready(&self, forget: impl FnOnce(UpdateChannel, &R) -> bool) {
        self.0
            .lock()
            .ready
            .take_if(|(channel, ready)| forget(*channel, ready));
    }

    #[cfg(target_os = "linux")]
    pub(crate) fn state(&self) -> &Mutex<WorkerState<R, I>> {
        &self.0
    }

    #[cfg(any(target_os = "linux", test))]
    pub(crate) fn finish_install(&self) {
        let mut state = self.0.lock();
        if state.active == WorkerActivity::Installing {
            state.active = WorkerActivity::Idle;
        }
    }

    #[cfg(any(target_os = "linux", test))]
    pub(crate) fn start(
        &self,
        thread: &'static str,
        failure: &'static str,
        run: impl FnOnce() + Send + 'static,
    ) -> bool
    where
        R: Send + 'static,
        I: Send + 'static,
    {
        self.start_install_with(failure, run, |job| {
            crate::counted::thread_under(thread, crate::counted::token(), job)
        })
    }

    #[cfg(any(target_os = "linux", test))]
    fn start_install_with(
        &self,
        failure: &'static str,
        run: impl FnOnce() + Send + 'static,
        spawn: impl FnOnce(Box<dyn FnOnce() + Send>) -> std::io::Result<()>,
    ) -> bool
    where
        R: Send + 'static,
        I: Send + 'static,
    {
        {
            let mut state = self.0.lock();
            if state.active != WorkerActivity::Idle {
                return false;
            }
            state.active = WorkerActivity::Installing;
        }
        if let Err(problem) = spawn(Box::new(run)) {
            log::warn!("[updater] {failure}: {problem}");
            let mut state = self.0.lock();
            if state.active == WorkerActivity::Installing {
                state.active = WorkerActivity::Idle;
            }
            return false;
        }
        true
    }

    pub(crate) fn start_session(
        &self,
        thread: &'static str,
        failure: &'static str,
        run: impl FnOnce(u64) + Send + 'static,
    ) -> Option<u64>
    where
        R: Send + 'static,
        I: Send + 'static,
    {
        self.start_session_with(failure, run, |job| {
            crate::counted::thread_under(thread, crate::counted::token(), job)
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
        I: Send + 'static,
    {
        let (previous, session) = {
            let mut state = self.0.lock();
            if state.active != WorkerActivity::Idle {
                return None;
            }
            let previous = state.session;
            state.active = WorkerActivity::Checking;
            state.session = previous.wrapping_add(1);
            (previous, state.session)
        };
        if let Err(problem) = spawn(Box::new(move || run(session))) {
            log::warn!("[updater] {failure}: {problem}");
            let mut state = self.0.lock();
            state.active = WorkerActivity::Idle;
            if state.session == session {
                state.session = previous;
            }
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
        I: Send + 'static,
        V: Send + 'static,
    {
        let worker = self.clone();
        self.start_session(thread, failure, move |session| {
            let value = run();
            {
                let mut state = worker.0.lock();
                state.active = WorkerActivity::Idle;
                update(&value, &mut state.ready);
            }
            finish(session, value);
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
