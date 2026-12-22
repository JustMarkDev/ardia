use std::sync::Arc;

use super::AppCoordinator;

const CONTROL_SOCKET_RETRY: std::time::Duration = std::time::Duration::from_millis(500);
const CONTROL_SOCKET_RETRIES: u32 = 20;

struct ControlSocketSlot {
    path: Option<std::path::PathBuf>,
    data_dir: Option<std::path::PathBuf>,
    server: Option<crate::ipc::socket::ControlServer>,
    problem: Option<String>,
    scope: crate::control_scope::ControlScope,
    epoch: u64,
    retry_scheduled: bool,
    retries: u32,
    retry_token: u64,
    retry_delay: std::time::Duration,
}

impl ControlSocketSlot {
    fn cancel_retry(&mut self) {
        self.retry_scheduled = false;
        self.retries = 0;
        self.retry_token += 1;
    }
}

impl Default for ControlSocketSlot {
    fn default() -> Self {
        Self {
            path: None,
            data_dir: None,
            server: None,
            problem: None,
            scope: crate::control_scope::ControlScope::PROCESS,
            epoch: 0,
            retry_scheduled: false,
            retries: 0,
            retry_token: 0,
            retry_delay: CONTROL_SOCKET_RETRY,
        }
    }
}

#[derive(Default)]
pub(super) struct ControlSocket {
    slot: parking_lot::Mutex<ControlSocketSlot>,
    start: parking_lot::Mutex<()>,
}

impl AppCoordinator {
    pub fn configure_control_socket(
        self: &Arc<Self>,
        data_dir: std::path::PathBuf,
        path: Option<std::path::PathBuf>,
    ) {
        let disabled = path.is_none().then(|| {
            let note = "Control socket disabled. Restart Ardia without --no-ipc to enable it.";
            log::info!("{note}");
            note.to_owned()
        });
        let old = {
            let mut slot = self.control_socket.slot.lock();
            slot.data_dir = Some(data_dir);
            slot.path = path;
            slot.problem = disabled;
            slot.scope = crate::control_scope::ControlScope::current();
            slot.epoch += 1;
            slot.cancel_retry();
            slot.server.take()
        };
        {
            let _restarts_wait = self.control_socket.start.lock();
            drop(old);
        }
        crate::control_signals::register_wake(self);
        let _ = self.ensure_control_socket();
        self.signal.emit(ardia_ui::host_data::HostTopics::PLUGINS);
    }

    pub(crate) fn control_socket_problem(&self) -> Option<String> {
        self.control_socket.slot.lock().problem.clone()
    }

    pub(crate) fn schedule_control_socket_retry(self: &Arc<Self>, epoch: u64, token: u64) {
        let (delay, scope) = {
            let mut slot = self.control_socket.slot.lock();
            if slot.epoch != epoch
                || slot.retry_token != token
                || slot.retry_scheduled
                || slot.retries >= CONTROL_SOCKET_RETRIES
                || slot.path.is_none()
                || self.is_shutting_down()
            {
                return;
            }
            slot.retry_scheduled = true;
            slot.retries += 1;
            (slot.retry_delay, slot.scope)
        };
        let weak = self.weak();
        let started = crate::counted::schedule_under("control socket retry", delay, move || {
            let Some(coordinator) = weak.upgrade() else {
                return;
            };
            scope.run(|| {
                let _ = coordinator.run_control_socket_retry(epoch, token);
            });
        });
        if !started {
            log::warn!("the control socket retry couldn't be scheduled");
            self.control_socket.slot.lock().retry_scheduled = false;
        }
    }

    pub(crate) fn run_control_socket_retry(self: &Arc<Self>, epoch: u64, token: u64) -> bool {
        self.start_control_socket(epoch, Some(token))
    }

    pub fn ensure_control_socket(self: &Arc<Self>) -> bool {
        let (scope, epoch) = {
            let slot = self.control_socket.slot.lock();
            (slot.scope, slot.epoch)
        };
        if scope == crate::control_scope::ControlScope::current() {
            self.ensure_control_socket_for(epoch)
        } else {
            scope.run(|| self.ensure_control_socket_for(epoch))
        }
    }

    pub(crate) fn ensure_control_socket_for(self: &Arc<Self>, epoch: u64) -> bool {
        self.start_control_socket(epoch, None)
    }

    fn start_control_socket(self: &Arc<Self>, epoch: u64, retry: Option<u64>) -> bool {
        let one_start_at_a_time = self.control_socket.start.lock();
        let (path, data_dir, stale) = {
            let mut slot = self.control_socket.slot.lock();
            if slot.epoch != epoch {
                return false;
            }
            if let Some(token) = retry {
                if slot.retry_token != token {
                    return false;
                }
                slot.retry_scheduled = false;
            }
            if self.is_shutting_down() {
                return false;
            }
            if slot
                .server
                .as_ref()
                .is_some_and(crate::ipc::socket::ControlServer::healthy)
            {
                return true;
            }
            let Some(path) = slot.path.clone() else {
                return false;
            };
            (path, slot.data_dir.clone(), slot.server.take())
        };
        if stale.is_some() {
            log::warn!(
                "control socket stopped or disappeared; recreating {}",
                path.display()
            );
            drop(stale);
        }
        match crate::ipc::socket::ControlServer::start(path.clone(), self) {
            Ok(server) => {
                let mut recovered = false;
                let superseded = {
                    let mut slot = self.control_socket.slot.lock();
                    if self.is_shutting_down()
                        || slot.epoch != epoch
                        || slot.path.as_ref() != Some(&path)
                    {
                        Some(server)
                    } else {
                        slot.server = Some(server);
                        recovered = slot.problem.take().is_some();
                        slot.cancel_retry();
                        None
                    }
                };
                let installed = superseded.is_none();
                drop(superseded);
                drop(one_start_at_a_time);
                if installed {
                    if recovered {
                        log::info!("control socket is available again");
                        self.signal.emit(ardia_ui::host_data::HostTopics::PLUGINS);
                    }
                    if let Some(dir) = data_dir {
                        crate::instance::deliver_queued(&dir, None, self);
                    }
                    true
                } else {
                    false
                }
            }
            Err(problem) => {
                let note = format!(
                    "Control socket unavailable. {problem} Turn Command Line off and on to retry."
                );
                let (changed, token) = {
                    let mut slot = self.control_socket.slot.lock();
                    if slot.epoch != epoch || self.is_shutting_down() {
                        return false;
                    }
                    let changed = slot.problem.replace(note.clone()).as_ref() != Some(&note);
                    (changed, slot.retry_token)
                };
                drop(one_start_at_a_time);
                if changed {
                    log::warn!("{note}");
                    self.signal.emit(ardia_ui::host_data::HostTopics::PLUGINS);
                }
                if problem.kind() == std::io::ErrorKind::AddrInUse {
                    self.schedule_control_socket_retry(epoch, token);
                }
                false
            }
        }
    }

    pub fn control_socket_healthy(&self) -> bool {
        self.control_socket
            .slot
            .lock()
            .server
            .as_ref()
            .is_some_and(crate::ipc::socket::ControlServer::healthy)
    }

    pub fn stop_control_socket(&self) {
        let server = {
            let mut slot = self.control_socket.slot.lock();
            slot.path = None;
            slot.problem = None;
            slot.epoch += 1;
            slot.cancel_retry();
            slot.server.take()
        };
        drop(server);
    }

    pub(crate) fn control_socket_scope(&self) -> crate::control_scope::ControlScope {
        self.control_socket.slot.lock().scope
    }
}

#[cfg(all(test, unix))]
impl AppCoordinator {
    pub(crate) fn set_control_socket_retry_delay(&self, delay: std::time::Duration) {
        self.control_socket.slot.lock().retry_delay = delay;
    }

    pub(crate) fn control_socket_server_scope(&self) -> Option<crate::control_scope::ControlScope> {
        self.control_socket
            .slot
            .lock()
            .server
            .as_ref()
            .map(crate::ipc::socket::ControlServer::scope)
    }

    pub(crate) fn control_socket_fd_copies(&self) -> Vec<std::os::fd::OwnedFd> {
        self.control_socket
            .slot
            .lock()
            .server
            .as_ref()
            .map(crate::ipc::socket::ControlServer::fd_copies)
            .unwrap_or_default()
    }

    pub(crate) fn control_socket_epoch(&self) -> u64 {
        self.control_socket.slot.lock().epoch
    }

    pub(crate) fn take_control_socket_server(&self) -> Option<crate::ipc::socket::ControlServer> {
        self.control_socket.slot.lock().server.take()
    }

    pub(crate) fn control_socket_retry_state(&self) -> (bool, u32) {
        let slot = self.control_socket.slot.lock();
        (slot.retry_scheduled, slot.retries)
    }

    pub(crate) fn control_socket_retry_token(&self) -> u64 {
        self.control_socket.slot.lock().retry_token
    }
}
