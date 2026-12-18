use super::{AppCoordinator, ControlPeer, PeerToken, Policy};

const LAUNCH_ONLY_ADMISSIONS: &str = "control_launch_only_admissions";
const LINUX_PEER_REFUSALS: &str = "control_linux_peer_refusals";

pub(super) fn refused() {
    ardia_telemetry::counts::count(LINUX_PEER_REFUSALS);
}

pub(super) fn launch_only(policy: &Policy, peer: &ControlPeer, token: &PeerToken) -> bool {
    let allowed = token.belongs_to_current_user()
        && peer.path.as_deref().is_some_and(|path| {
            policy.own_code.as_ref().and_then(|own| own.path.as_deref()) == Some(path)
                || policy
                    .own_executable
                    .as_deref()
                    .is_some_and(|own| crate::control_peer::launched_from_own_install(own, path))
        });
    if allowed {
        ardia_telemetry::counts::count(LAUNCH_ONLY_ADMISSIONS);
    }
    allowed
}

impl AppCoordinator {
    pub(crate) fn control_connection_launch_only(&self, connection: u64) -> bool {
        self.control_gate()
            .state
            .lock()
            .live
            .get(&connection)
            .is_some_and(|live| live.grant.launch_only)
    }
}
