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

pub(crate) fn download_signed(
    transport: &dyn Transport,
    follows_redirects: bool,
    url: &str,
    bytes: u64,
    sha256: &[u8; SHA256_BYTES],
    partial: &Path,
    destination: &Path,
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
    let finished = fetch_signed_file(transport, follows_redirects, url, bytes, sha256, &mut file);
    drop(file);
    if let Err(failure) = finished.and_then(|()| std::fs::rename(partial, destination).map_err(io))
    {
        std::fs::remove_file(partial).ok();
        return Err(failure);
    }
    Ok(())
}

pub(crate) struct WorkerState<R, I = ()> {
    pub(crate) running: bool,
    #[cfg(target_os = "linux")]
    pub(crate) install: Option<I>,
    #[cfg(not(target_os = "linux"))]
    _install: std::marker::PhantomData<I>,
    pub(crate) ready: Option<(UpdateChannel, R)>,
}

impl<R, I> Default for WorkerState<R, I> {
    fn default() -> Self {
        Self {
            running: false,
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
        self.0.lock().running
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
        {
            let mut state = self.0.lock();
            if state.running {
                return false;
            }
            state.running = true;
        }
        if let Err(problem) = crate::counted::thread_under(thread, crate::counted::token(), run) {
            log::warn!("[updater] {failure}: {problem}");
            self.0.lock().running = false;
            return false;
        }
        true
    }

    pub(crate) fn begin<V>(
        &self,
        thread: &'static str,
        failure: &'static str,
        run: impl FnOnce() -> V + Send + 'static,
        update: impl FnOnce(&V, &mut Option<(UpdateChannel, R)>) + Send + 'static,
        finish: impl FnOnce(V) + Send + 'static,
    ) -> bool
    where
        R: Send + 'static,
        I: Send + 'static,
        V: Send + 'static,
    {
        let worker = self.clone();
        self.start(thread, failure, move || {
            let value = run();
            {
                let mut state = worker.0.lock();
                state.running = false;
                update(&value, &mut state.ready);
            }
            finish(value);
        })
    }
}
