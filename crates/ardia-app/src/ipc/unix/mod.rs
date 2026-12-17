use std::io::{self, Write};
use std::os::fd::AsRawFd;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Weak};
use std::thread::JoinHandle;
use std::time::Duration;

pub use super::wire::{
    ANSWER_TIMEOUT, APPLY_TIMEOUT, MAX_LINE, answer_line, answer_line_from, answer_wire_line,
};
use crate::coordinator::AppCoordinator;
use crate::plugins::os_fs::FileLock;

mod connection;
mod folder;
#[cfg(target_os = "macos")]
#[path = "macos.rs"]
mod platform;
#[cfg(not(target_os = "macos"))]
#[path = "linux.rs"]
mod platform;

pub use connection::{ExpiringWriter, expired, read_timeout};
pub use folder::{ancestor_problem, folder_problem, lock_path};
use folder::{claim, identity, only_owner_can_connect};
pub use platform::{extended_access, others_can_modify};

pub const MAX_CONNECTIONS: usize = 8;
pub const IDLE_TIMEOUT: Duration = Duration::from_secs(60);
const ACCEPT_BACKOFF: Duration = Duration::from_millis(50);

type Open = Arc<parking_lot::Mutex<std::collections::HashMap<u64, UnixStream>>>;

pub struct ControlServer {
    path: PathBuf,
    identity: Option<(u64, u64)>,
    stop: Arc<AtomicBool>,
    exited: Arc<AtomicBool>,
    scope: crate::control_scope::ControlScope,
    wake: Option<UnixStream>,
    thread: Option<JoinHandle<()>>,
    open: Open,
    _lock: FileLock,
}

impl std::fmt::Debug for ControlServer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ControlServer")
            .field("path", &self.path)
            .finish()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Access {
    None,
    DenyOnly,
    AllowsOthers,
    Unknown,
}

fn refused(problem: String) -> io::Error {
    io::Error::new(io::ErrorKind::PermissionDenied, problem)
}

pub(crate) fn peer_hung_up(stream: &UnixStream) -> bool {
    let mut probe = libc::pollfd {
        fd: stream.as_raw_fd(),
        events: libc::POLLOUT,
        revents: 0,
    };
    let ready = unsafe { libc::poll(&mut probe, 1, 0) };
    ready == 1 && probe.revents & (libc::POLLHUP | libc::POLLERR) != 0
}

pub fn same_user(stream: &UnixStream) -> bool {
    platform::peer_uid(stream).is_some_and(|uid| uid == unsafe { libc::geteuid() })
}

impl ControlServer {
    pub fn start(path: PathBuf, coordinator: &Arc<AppCoordinator>) -> io::Result<Self> {
        if let Some(parent) = path.parent() {
            crate::private_folder::ensure(parent)?;
            if let Some(problem) = folder_problem(parent).or_else(|| ancestor_problem(parent)) {
                return Err(refused(problem));
            }
        }
        let (listener, lock) = claim(&path)?;
        crate::control_events::record_launch(&coordinator.store().snapshot());
        let identity = identity(&path);
        let (wake, woken) = UnixStream::pair()?;
        listener.set_nonblocking(true)?;
        let stop = Arc::new(AtomicBool::new(false));
        let exited = Arc::new(AtomicBool::new(false));
        let weak = Arc::downgrade(coordinator);
        let open: Open = Arc::default();
        let scope = crate::control_scope::ControlScope::current();
        let thread = std::thread::Builder::new()
            .name("ardia-control".into())
            .spawn({
                let stop = stop.clone();
                let exited = exited.clone();
                let open = open.clone();
                move || scope.run(|| accept_loop(listener, woken, weak, stop, exited, open))
            })?;
        log::info!("control socket at {}", path.display());
        Ok(Self {
            identity,
            path,
            stop,
            exited,
            scope,
            wake: Some(wake),
            thread: Some(thread),
            open,
            _lock: lock,
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn scope(&self) -> crate::control_scope::ControlScope {
        self.scope
    }

    #[cfg(test)]
    pub(crate) fn fd_copies(&self) -> Vec<std::os::fd::OwnedFd> {
        use std::os::fd::AsFd;
        let mut copies = vec![self._lock.as_fd().try_clone_to_owned().expect("lock copy")];
        if let Some(wake) = &self.wake {
            copies.push(wake.as_fd().try_clone_to_owned().expect("wake copy"));
        }
        copies
    }

    pub fn healthy(&self) -> bool {
        !self.stop.load(Ordering::Acquire)
            && !self.exited.load(Ordering::Acquire)
            && self.identity.is_some()
            && identity(&self.path) == self.identity
            && only_owner_can_connect(&self.path)
    }
}

impl Drop for ControlServer {
    fn drop(&mut self) {
        let _own_scope = self.scope.enter();
        #[cfg(test)]
        super::TEARDOWNS.with(|count| *count += 1);
        self.stop.store(true, Ordering::Release);
        crate::control_events::stop_all();
        crate::control_decide::stop_responders();
        crate::control_tabs::release_all_holds();
        let served: Vec<u64> = self.open.lock().keys().copied().collect();
        crate::control_ops::devtools::close_served(&served);
        if let Some(wake) = self.wake.take() {
            let _ = wake.shutdown(std::net::Shutdown::Both);
        }
        for (_, stream) in self.open.lock().drain() {
            let _ = stream.shutdown(std::net::Shutdown::Both);
        }
        if let Some(thread) = self.thread.take() {
            super::join_unless_current(thread);
        }
        if self.identity.is_some() && identity(&self.path) == self.identity {
            let _ = std::fs::remove_file(&self.path);
        }
    }
}

fn wait_for_clients(listener: &UnixListener, woken: &UnixStream) -> bool {
    let mut fds = [
        libc::pollfd {
            fd: listener.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        },
        libc::pollfd {
            fd: woken.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        },
    ];
    loop {
        let ready = unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as libc::nfds_t, -1) };
        if ready >= 0 {
            break;
        }
        if io::Error::last_os_error().kind() != io::ErrorKind::Interrupted {
            return false;
        }
    }
    fds[1].revents == 0 && fds[0].revents & libc::POLLIN != 0
}

fn next_client(listener: &UnixListener) -> Option<UnixStream> {
    loop {
        match listener.accept() {
            Ok((stream, _)) => return stream.set_nonblocking(false).is_ok().then_some(stream),
            Err(problem) if problem.kind() == io::ErrorKind::Interrupted => {}
            Err(problem) if problem.kind() == io::ErrorKind::WouldBlock => return None,
            Err(problem) => {
                log::debug!("the control socket couldn't take a client: {problem}");
                std::thread::sleep(ACCEPT_BACKOFF);
                return None;
            }
        }
    }
}

struct ExitMark(Arc<AtomicBool>);

impl Drop for ExitMark {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Release);
    }
}

fn accept_loop(
    listener: UnixListener,
    woken: UnixStream,
    coordinator: Weak<AppCoordinator>,
    stop: Arc<AtomicBool>,
    exited: Arc<AtomicBool>,
    streams: Open,
) {
    let _exited = ExitMark(exited);
    let open = Arc::new(AtomicUsize::new(0));
    while !stop.load(Ordering::Acquire) && wait_for_clients(&listener, &woken) {
        while let Some(stream) = next_client(&listener) {
            if stop.load(Ordering::Acquire) {
                return;
            }
            admit(stream, &open, &coordinator, &stop, &streams);
        }
    }
}

fn admit(
    stream: UnixStream,
    open: &Arc<AtomicUsize>,
    coordinator: &Weak<AppCoordinator>,
    stop: &Arc<AtomicBool>,
    streams: &Open,
) {
    if !same_user(&stream) {
        ardia_telemetry::counts::count("cli_socket_other_users_refused");
        return;
    }
    if open.fetch_add(1, Ordering::AcqRel) >= MAX_CONNECTIONS {
        open.fetch_sub(1, Ordering::AcqRel);
        let mut stream = stream;
        let _ = writeln!(
            stream,
            "{}",
            crate::control_doorbell::refusal_line(crate::control_doorbell::Outcome::Full)
        );
        return;
    }
    let coordinator = coordinator.clone();
    let stop = stop.clone();
    let counted = open.clone();
    let streams = streams.clone();
    let scope = crate::control_scope::ControlScope::current();
    let spawned = std::thread::Builder::new()
        .name("ardia-control-client".into())
        .spawn(move || {
            let _scope = scope.enter();
            connection::serve(stream, &coordinator, &stop, &streams);
            counted.fetch_sub(1, Ordering::AcqRel);
        });
    if spawned.is_err() {
        open.fetch_sub(1, Ordering::AcqRel);
    }
}

#[cfg(test)]
mod tests;
