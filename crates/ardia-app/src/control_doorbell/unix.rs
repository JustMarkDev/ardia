use std::os::unix::net::UnixStream as Stream;
use std::sync::atomic::Ordering;

use super::*;
use crate::control_peer::Verdict;

use crate::platform::doorbell_admission as platform;

impl AppCoordinator {
    pub fn admit_control_peer(
        &self,
        connection: u64,
        stream: &Stream,
        stop: &AtomicBool,
    ) -> Result<Grant, Option<Outcome>> {
        use std::os::fd::AsRawFd;
        let policy = self.control_policy();
        let gate = self.control_gate();
        let instance = Grant {
            instance: true,
            ..Grant::default()
        };
        if policy.same_user_is_enough {
            return self.register_stream(&gate, connection, instance, stream);
        }
        let peers = gate.peers.lock().clone();
        let Some((peer, token)) = peers.identify(stream.as_raw_fd()) else {
            platform::refused();
            return Err(None);
        };
        if platform::launch_only(&policy, &peer, &token) {
            return self.register_stream(
                &gate,
                connection,
                Grant {
                    launch_only: true,
                    ..instance
                },
                stream,
            );
        }
        let changing = gate.approvals_changing.lock();
        let now = now_seconds();
        let approvals = self
            .config
            .data_dir
            .as_deref()
            .map(|dir| crate::control_approvals::load(dir, now).entries)
            .unwrap_or_default();
        let key = match policy.verdict(&peer, &approvals, now) {
            Verdict::Ardia | Verdict::SameUser => {
                return self.register_stream(&gate, connection, instance, stream);
            }
            _ if !self.program_control_on() => {
                platform::refused();
                return Err(Some(Outcome::Off));
            }
            Verdict::Approved(key) => {
                let carried_over = peer.approval_key().as_ref() != Some(&key);
                let until = approvals
                    .iter()
                    .find(|a| a.key == key)
                    .and_then(|a| a.until);
                let grant = Grant {
                    key: Some(key),
                    until,
                    ..Grant::default()
                };
                let registered = self.register_stream(&gate, connection, grant, stream);
                if carried_over && registered.is_ok() {
                    ardia_telemetry::counts::count(crate::control_peer::APPROVALS_CARRIED_OVER);
                }
                return registered;
            }
            Verdict::Ask(key) => key,
        };
        drop(changing);
        log::info!(
            "control: asking whether {} ({}) may control Ardia",
            peer.name(),
            peer.signed_by()
        );
        let (sender, admitted) = std::sync::mpsc::sync_channel(1);
        let ring = {
            let mut state = gate.state.lock();
            if !self.program_control_on() {
                ardia_telemetry::counts::count("cli_socket_admissions_after_off");
                return Err(Some(Outcome::Off));
            }
            let ring = state.doorbell.ring(connection, &peer, key, token, now);
            if !matches!(ring, Ring::Refused(_)) {
                state.senders.insert(connection, sender);
                if let Ok(copy) = PeerHandle::capture(stream) {
                    state.waiting_peers.insert(connection, copy);
                }
            }
            ring
        };
        match ring {
            Ring::Refused(outcome) => return Err(Some(outcome)),
            Ring::Joined(_) => {}
            Ring::Asked(question) => self.post(move |me| {
                let steps = me
                    .control_gate()
                    .state
                    .lock()
                    .prompts
                    .asked(question, now_seconds());
                me.run_prompt_steps(steps);
            }),
        }
        loop {
            match admitted.recv_timeout(TICK) {
                Ok(Admission::Open(grant)) => return Ok(grant),
                Ok(Admission::Refused(outcome)) => return Err(Some(outcome)),
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                    return Err(Some(Outcome::Left));
                }
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
            }
            if stop.load(Ordering::Acquire) {
                let mut state = gate.state.lock();
                state.senders.remove(&connection);
                state.waiting_peers.remove(&connection);
                state.doorbell.leave(connection);
                drop(state);
                self.control_check(&gate, &*peers);
                return Err(Some(Outcome::Stopped));
            }
            self.control_check(&gate, &*peers);
        }
    }

    fn control_check(&self, gate: &ControlGate, peers: &dyn PeerSource) {
        self.prune_left(gate);
        let ended = gate
            .state
            .lock()
            .doorbell
            .check(now_seconds(), |t| peers.alive(t));
        self.deliver(gate, ended);
    }

    fn register_stream(
        &self,
        gate: &ControlGate,
        connection: u64,
        grant: Grant,
        stream: &Stream,
    ) -> Result<Grant, Option<Outcome>> {
        let peer = PeerHandle::capture(stream).map_err(|_| None)?;
        self.register_live(gate, connection, grant, peer)
            .map_err(Some)
    }
}
