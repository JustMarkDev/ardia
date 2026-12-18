use super::IpcTransport;
use crate::control_doorbell::{Grant, Outcome};
use crate::coordinator::AppCoordinator;
use crate::ipc::socket::{Pipe, hang_up};

pub(in crate::control_doorbell) struct PeerHandle(Pipe);

impl IpcTransport for PeerHandle {
    const FULL_CODE: &'static str = "busy";
    const CONNECTION_TOKENS_ONLY: bool = true;
    const DETACH_ON_STOP: bool = true;

    fn left(&self) -> bool {
        self.0.peer_left()
    }

    fn hung_up(&self) -> bool {
        false
    }

    fn hang_up(&self) {
        hang_up(&self.0);
    }
}

#[cfg(test)]
impl PeerHandle {
    pub(in crate::control_doorbell) fn into_pipe(self) -> Pipe {
        self.0
    }

    pub(in crate::control_doorbell) fn pair() -> (Self, Self) {
        let file = std::os::windows::io::OwnedHandle::from(tempfile::tempfile().unwrap());
        let pipe = Pipe::from(file);
        (Self(pipe.clone()), Self(pipe))
    }
}

impl AppCoordinator {
    pub(crate) fn admit_same_user_peer(
        &self,
        connection: u64,
        ardia: bool,
        pipe: Pipe,
    ) -> Result<(), Outcome> {
        let grant = Grant {
            instance: ardia,
            ..Grant::default()
        };
        self.register_live(&self.control_gate(), connection, grant, PeerHandle(pipe))
            .map(|_| ())
    }
}
