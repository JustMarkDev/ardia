use super::{ControlPeer, PeerToken, Policy};

pub(super) fn refused() {}

pub(super) fn launch_only(_: &Policy, _: &ControlPeer, _: &PeerToken) -> bool {
    false
}
