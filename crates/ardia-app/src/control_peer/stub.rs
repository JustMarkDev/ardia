use super::{ControlPeer, PeerToken};

pub fn alive(_: &PeerToken) -> bool {
    false
}

pub fn resolve(token: &PeerToken) -> ControlPeer {
    ControlPeer::unknown(token.pid())
}

pub fn resolve_self() -> ControlPeer {
    ControlPeer::unknown(std::process::id() as i32)
}
