#[cfg(unix)]
use crate::control_peer::ControlPeer;
use crate::control_peer::PeerToken;

#[cfg(unix)]
mod unix;
#[cfg(windows)]
mod windows;

#[cfg(unix)]
pub(super) use unix::PeerHandle;
#[cfg(unix)]
pub use unix::{peer_hung_up, peer_left};
#[cfg(windows)]
pub(super) use windows::PeerHandle;

pub(super) trait IpcTransport {
    const FULL_CODE: &'static str = "refused";
    const CONNECTION_TOKENS_ONLY: bool;
    const DETACH_ON_STOP: bool;

    fn left(&self) -> bool;
    fn hung_up(&self) -> bool;
    fn hang_up(&self);
}

#[cfg(not(any(unix, windows)))]
pub(super) type PeerHandle = std::convert::Infallible;

#[cfg(not(any(unix, windows)))]
impl IpcTransport for PeerHandle {
    const CONNECTION_TOKENS_ONLY: bool = true;
    const DETACH_ON_STOP: bool = false;

    fn left(&self) -> bool {
        match *self {}
    }
    fn hung_up(&self) -> bool {
        match *self {}
    }
    fn hang_up(&self) {
        match *self {}
    }
}

pub trait PeerSource: Send + Sync {
    #[cfg(unix)]
    fn identify(&self, fd: std::os::fd::RawFd) -> Option<(ControlPeer, PeerToken)>;
    fn alive(&self, token: &PeerToken) -> bool;
}

pub(super) struct SystemPeers;

impl PeerSource for SystemPeers {
    #[cfg(unix)]
    fn identify(&self, fd: std::os::fd::RawFd) -> Option<(ControlPeer, PeerToken)> {
        let token = crate::control_peer::peer_token(fd)?;
        Some((crate::control_peer::resolve(&token), token))
    }

    fn alive(&self, token: &PeerToken) -> bool {
        crate::control_peer::alive(token)
    }
}
