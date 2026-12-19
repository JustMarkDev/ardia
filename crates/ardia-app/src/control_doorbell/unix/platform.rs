use crate::control_peer::{ControlPeer, PeerToken, Policy};

pub(crate) fn refused() {}

pub(crate) fn launch_only(_: &Policy, _: &ControlPeer, _: &PeerToken) -> bool {
    false
}
