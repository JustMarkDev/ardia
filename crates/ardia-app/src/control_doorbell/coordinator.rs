use std::sync::atomic::Ordering;

use ardia_ui::host_data::HostTopics;
use ardia_ui::settings::data::SettingsQuery;

use super::*;
use crate::coordinator::ShellEffect;

impl AppCoordinator {
    pub fn control_gate(&self) -> Arc<ControlGate> {
        Arc::clone(&self.control_gate)
    }

    pub fn control_policy(&self) -> Arc<Policy> {
        let gate = self.control_gate();
        let mut policy = gate.policy.lock();
        policy
            .get_or_insert_with(|| {
                let test = std::env::var(crate::control_peer::TEST_ENV).ok();
                Arc::new(Policy::for_launch(self.config.scratch, test.as_deref()))
            })
            .clone()
    }

    pub fn set_control_policy(&self, policy: Policy) {
        *self.control_gate().policy.lock() = Some(Arc::new(policy));
    }

    pub fn set_control_peers(&self, peers: Arc<dyn PeerSource>) {
        *self.control_gate().peers.lock() = peers;
    }

    pub(crate) fn control_doorbell_on(&self) -> bool {
        !self.control_policy().same_user_is_enough
    }

    pub(super) fn deliver(&self, gate: &ControlGate, ended: Vec<Ended>) {
        if ended.is_empty() {
            return;
        }
        let mut state = gate.state.lock();
        let on = self.program_control_on();
        for end in &ended {
            let _counting = end.counted_under.enter();
            if let Some(field) = doorbell_outcome_field(end.outcome) {
                ardia_telemetry::counts::count(field);
            }
            if end.outcome != Outcome::Once && end.outcome != Outcome::Unsaved {
                log::info!("control: ask {} ended {:?}", end.ask, end.outcome);
            }
            let admit = end.admit && on;
            if end.admit && !on {
                ardia_telemetry::counts::count("cli_socket_admissions_after_off");
            }
            for connection in &end.connections {
                let waiting = state.waiting_peers.remove(connection);
                if admit && let Some(peer) = waiting {
                    gate.served_programs.store(true, Ordering::Release);
                    state
                        .live
                        .insert(*connection, LiveConnection::new(end.grant.clone(), peer));
                }
                if let Some(sender) = state.senders.remove(connection) {
                    let admission = if admit {
                        Admission::Open(end.grant.clone())
                    } else if end.admit {
                        Admission::Refused(Outcome::Off)
                    } else {
                        Admission::Refused(end.outcome)
                    };
                    let _ = sender.try_send(admission);
                }
            }
        }
        drop(state);
        let asks: Vec<u64> = ended.iter().map(|e| e.ask).collect();
        self.post(move |me| {
            for ask in asks {
                let steps = me.control_gate().state.lock().prompts.ended(ask);
                me.run_prompt_steps(steps);
            }
        });
    }

    pub(super) fn prune_left(&self, gate: &ControlGate) {
        let mut state = gate.state.lock();
        let GateState {
            waiting_peers,
            senders,
            doorbell,
            ..
        } = &mut *state;
        waiting_peers.retain(|connection, peer| {
            if peer.left() {
                senders.remove(connection);
                doorbell.leave(*connection);
                return false;
            }
            true
        });
    }

    pub fn answer_control_peer(&self, ask: u64, result: PromptResult) {
        let steps = self
            .control_gate()
            .state
            .lock()
            .prompts
            .answered(ask, result, now_seconds());
        self.run_prompt_steps(steps);
    }

    pub(super) fn run_prompt_steps(&self, steps: Vec<PromptStep>) {
        for step in steps {
            match step {
                PromptStep::Show(question) => {
                    let _counting = question.asked_under.enter();
                    ardia_telemetry::counts::count("cli_socket_doorbells_shown");
                    let window = crate::ipc::control_window(&self.store().snapshot());
                    self.effect(ShellEffect::AskControlPeer { question, window });
                }
                PromptStep::Dismiss(ask) => self.effect(ShellEffect::DismissControlPeer { ask }),
                PromptStep::Answer(ask, outcome) => self.settle_control_ask_off_main(ask, outcome),
            }
        }
    }

    fn settle_control_ask_off_main(&self, ask: u64, outcome: Outcome) {
        let me = self.weak();
        let consent = ardia_telemetry::counts::consent_in_scope();
        let answered_under = consent.clone();
        let spawned = std::thread::Builder::new()
            .name("ardia-control-answer".into())
            .spawn(move || {
                if let Some(coordinator) = me.upgrade() {
                    ardia_telemetry::counts::counting_under(answered_under, || {
                        coordinator.settle_control_ask(ask, outcome)
                    });
                }
            });
        if spawned.is_err() {
            ardia_telemetry::counts::counting_under(consent, || {
                self.settle_control_ask(ask, outcome)
            });
        }
    }

    fn settle_control_ask(&self, ask: u64, outcome: Outcome) {
        let dir = self.config.data_dir.clone();
        let undo_dir = dir.clone();
        self.settle_with(
            ask,
            outcome,
            |approval| {
                dir.as_deref()
                    .and_then(|dir| crate::control_approvals::add(dir, approval, now_seconds()))
            },
            |approval| {
                if let Some(dir) = undo_dir.as_deref() {
                    let _ = crate::control_approvals::revoke(dir, &approval.key, now_seconds());
                }
            },
        );
    }

    pub(super) fn settle_with(
        &self,
        ask: u64,
        outcome: Outcome,
        save: impl FnOnce(StoredApproval) -> Option<Vec<String>>,
        undo: impl FnOnce(&StoredApproval),
    ) {
        let gate = self.control_gate();
        let _changing = gate.approvals_changing.lock();
        let peers = gate.peers.lock().clone();
        self.prune_left(&gate);
        let now = now_seconds();
        let pending = gate
            .state
            .lock()
            .doorbell
            .approval_for(ask, outcome, now, |t| peers.alive(t));
        let evicted = pending.clone().and_then(save);
        let saved = evicted.is_some();
        let mut kept = false;
        let (_, ended) = gate.state.lock().doorbell.answer(
            ask,
            outcome,
            now,
            |t| peers.alive(t),
            |approval| {
                kept = saved && pending.as_ref() == Some(&approval);
                kept
            },
        );
        let mut synced = Vec::new();
        let mut revoked_ids = Vec::new();
        {
            let mut state = gate.state.lock();
            if kept && let Some(approval) = &pending {
                for (&conn, live) in &mut state.live {
                    if !live.retired && live.grant.key.as_deref() == Some(approval.key.as_str()) {
                        live.grant.until = approval.until;
                        if live.issued_token {
                            synced.push((conn, approval.until));
                        }
                    }
                }
            }
            if let Some(evicted) = evicted {
                for key in evicted {
                    state.retire_key(&key, &mut revoked_ids);
                }
            }
        }
        if !synced.is_empty() || !revoked_ids.is_empty() {
            self.post(move |me| {
                for (conn, until) in synced {
                    me.sync_devtools_grant(conn, until);
                }
                for id in revoked_ids {
                    me.revoke_devtools_grant(id);
                }
            });
        }
        if saved
            && !kept
            && let Some(orphan) = &pending
        {
            ardia_telemetry::counts::count("cli_socket_approvals_undone");
            undo(orphan);
        }
        let refresh = ended
            .iter()
            .any(|e| matches!(e.outcome, Outcome::HalfHour | Outcome::Always));
        self.deliver(&gate, ended);
        if refresh {
            self.post(|me| me.refresh_settings_values(vec![SettingsQuery::ControlApprovals]));
        }
    }

    pub(super) fn register_live(
        &self,
        gate: &ControlGate,
        connection: u64,
        grant: Grant,
        peer: PeerHandle,
    ) -> Result<Grant, Outcome> {
        let mut state = gate.state.lock();
        if !grant.instance && !self.program_control_on() {
            ardia_telemetry::counts::count("cli_socket_admissions_after_off");
            return Err(Outcome::Off);
        }
        gate.served_programs.store(true, Ordering::Release);
        state
            .live
            .insert(connection, LiveConnection::new(grant.clone(), peer));
        Ok(grant)
    }

    pub(crate) fn control_closed(&self, connection: u64) {
        let closed = self.control_gate().state.lock().live.remove(&connection);
        if closed.is_some_and(|live| live.issued_token) {
            let id = token_grant_for_connection(connection);
            self.post(move |me| me.revoke_devtools_grant(id));
        }
    }

    fn with_live_connection<T>(
        &self,
        connection: u64,
        use_live: impl FnOnce(&mut LiveConnection) -> Option<T>,
    ) -> Option<T> {
        let gate = self.control_gate();
        let mut state = gate.state.lock();
        let live = state
            .live
            .get_mut(&connection)
            .filter(|live| !live.retired)?;
        if live.grant.key.is_some() && live.grant.until.is_some_and(|until| until <= now_seconds())
        {
            ardia_telemetry::counts::count("cli_socket_expired_while_waiting");
            live.retire();
            let revoke = std::mem::take(&mut live.issued_token);
            drop(state);
            if revoke {
                let id = token_grant_for_connection(connection);
                self.post(move |me| me.revoke_devtools_grant(id));
            }
            return None;
        }
        use_live(live)
    }

    pub(crate) fn claim_control_token_scope(&self, connection: u64) -> Option<TokenScope> {
        if connection == 0 {
            return Some(TokenScope::Server);
        }
        self.with_live_connection(connection, |live| {
            if live.grant.launch_only
                || (PeerHandle::CONNECTION_TOKENS_ONLY && !self.program_control_on())
            {
                return None;
            }
            let server = live.grant.instance && !PeerHandle::CONNECTION_TOKENS_ONLY;
            live.issued_token = !server;
            Some(token_scope(
                server,
                live.grant.key.as_deref(),
                live.grant.until,
                connection,
            ))
        })
    }

    pub(crate) fn sync_devtools_grant(&self, connection: u64, until: Option<f64>) {
        let still_live = self
            .control_gate()
            .state
            .lock()
            .live
            .get(&connection)
            .is_some_and(|live| !live.retired && live.issued_token);
        if !still_live {
            return;
        }
        let Some(engine) = self.engine() else {
            return;
        };
        let id = token_grant_for_connection(connection);
        let call = engine.call_service_secret(
            crate::control_methods::DEVTOOLS_ENDPOINT_CALL,
            "",
            zeroize::Zeroizing::new(
                serde_json::json!({ "grant": id, "until": until, "updateOnly": true }).to_string(),
            ),
        );
        self.spawn(async move {
            if let Err(problem) = call.await {
                log::warn!("control: the engine didn't update a DevTools grant: {problem}");
            }
        });
    }

    pub(crate) fn revoke_devtools_grant(&self, id: String) {
        self.revoke_devtools_grant_attempt(id, 0);
    }

    fn revoke_devtools_grant_attempt(&self, id: String, attempt: u8) {
        let Some(engine) = self.engine() else {
            return;
        };
        let call = engine.call_service(
            crate::control_methods::DEVTOOLS_REVOKE_CALL,
            "",
            &serde_json::json!({ "grant": id }).to_string(),
        );
        let weak = self.weak();
        let token = crate::counted::token();
        let consent = ardia_telemetry::counts::consent_in_scope();
        self.spawn(async move {
            match call.await {
                Ok(reply) => {
                    let took = reply
                        .get("revoked")
                        .and_then(serde_json::Value::as_bool)
                        .unwrap_or(false)
                        || reply
                            .get("closed")
                            .and_then(serde_json::Value::as_i64)
                            .is_some_and(|n| n > 0);
                    if took {
                        ardia_telemetry::counts::counting_under(consent, || {
                            ardia_telemetry::counts::count("cli_socket_devtools_grants_revoked");
                        });
                    }
                }
                Err(problem) => {
                    if attempt < 2
                        && let Some(coordinator) = weak.upgrade()
                    {
                        let delay = Duration::from_millis(if attempt == 0 { 200 } else { 1000 });
                        let _ = coordinator.later_or_else_under(
                            "ardia-devtools-revoke",
                            token,
                            delay,
                            move |me| me.revoke_devtools_grant_attempt(id, attempt + 1),
                            || {},
                        );
                    } else {
                        log::warn!("control: the engine didn't revoke a DevTools grant: {problem}");
                    }
                }
            }
        });
    }

    pub(crate) fn admit_remote_control_connection(&self, connection: u64) {
        let gate = self.control_gate();
        gate.served_programs.store(true, Ordering::Release);
        gate.state
            .lock()
            .live
            .insert(connection, LiveConnection::remote(Grant::default()));
    }

    pub(crate) fn control_connection_live(&self, connection: u64) -> bool {
        connection == 0
            || self
                .with_live_connection(connection, |live| {
                    if live.peer.as_ref().is_some_and(|peer| peer.hung_up()) {
                        ardia_telemetry::counts::count("cli_socket_left_while_served");
                        live.retire();
                        return None;
                    }
                    Some(())
                })
                .is_some()
    }

    pub(crate) fn control_connection_instance(&self, connection: u64) -> bool {
        self.control_connection_matches(connection, |grant, retired| grant.instance && !retired)
    }

    pub(crate) fn control_connection_matches(
        &self,
        connection: u64,
        matches: impl FnOnce(&Grant, bool) -> bool,
    ) -> bool {
        self.control_gate()
            .state
            .lock()
            .live
            .get(&connection)
            .is_some_and(|live| matches(&live.grant, live.retired))
    }

    pub(crate) fn retire_control_programs(&self) {
        self.stop_remote_control_host();
        self.clear_file_arms();
        self.end_all_handoffs();
        let gate = self.control_gate();
        let mut revoking = Vec::new();
        let mut closing = Vec::new();
        let (ended, connections) = {
            let mut state = gate.state.lock();
            let connections =
                PeerHandle::DETACH_ON_STOP.then(|| state.live.keys().copied().collect::<Vec<_>>());
            for (&conn, live) in &mut state.live {
                if !live.grant.instance && !PeerHandle::DETACH_ON_STOP {
                    live.retire();
                }
                if std::mem::take(&mut live.issued_token) {
                    revoking.push(token_grant_for_connection(conn));
                }
            }
            if PeerHandle::DETACH_ON_STOP {
                closing.extend(
                    state
                        .live
                        .extract_if(|_, live| !live.grant.instance)
                        .filter_map(|(_, live)| live.peer),
                );
            }
            (state.doorbell.stop(), connections)
        };
        for peer in closing {
            peer.hang_up();
        }
        self.revoke_devtools_grants(revoking);
        self.deliver(&gate, ended);
        let connections =
            connections.unwrap_or_else(|| gate.state.lock().live.keys().copied().collect());
        for connection in &connections {
            crate::control_events::retire_connection(*connection);
            crate::control_decide::drop_responder(*connection);
        }
        let served = gate.served_programs.swap(false, Ordering::AcqRel);
        if served || !connections.is_empty() {
            crate::control_tabs::release_program_holds(&connections, served);
            let _ = self.push_cli_holds();
        }
    }

    pub(crate) fn revoke_control_key(
        &self,
        dir: &std::path::Path,
        key: &str,
    ) -> Result<bool, String> {
        let gate = self.control_gate();
        let _changing = gate.approvals_changing.lock();
        let revoked = crate::control_approvals::revoke(dir, key, now_seconds());
        let mut revoking = Vec::new();
        gate.state.lock().retire_key(key, &mut revoking);
        self.revoke_devtools_grants(revoking);
        revoked
    }

    fn revoke_devtools_grants(&self, ids: Vec<String>) {
        if !ids.is_empty() {
            self.post(move |me| {
                for id in ids {
                    me.revoke_devtools_grant(id);
                }
            });
        }
    }

    pub fn control_still_approved(&self, grant: &mut Grant) -> bool {
        let now = now_seconds();
        let (Some(key), Some(until)) = (&grant.key, grant.until) else {
            return true;
        };
        if until > now {
            return true;
        }
        let live = self.config.data_dir.as_deref().and_then(|dir| {
            crate::control_approvals::load(dir, now)
                .entries
                .into_iter()
                .find(|a| &a.key == key && a.live(now))
        });
        match live {
            Some(approval) => {
                grant.until = approval.until;
                true
            }
            None => false,
        }
    }

    pub(crate) fn note_approvals_seen(&self) {
        self.control_gate()
            .approvals_seen_ms
            .store(ardia_state::store::now_ms() as u64, Ordering::Relaxed);
    }

    pub(crate) fn arm_approvals_recheck(&self, approvals: &serde_json::Value) {
        if !timed_approvals(approvals) {
            return;
        }
        let gate = self.control_gate();
        if gate.recheck_armed.swap(true, Ordering::AcqRel) {
            return;
        }
        self.recheck_approvals_later(gate);
    }

    fn recheck_approvals_later(&self, gate: Arc<ControlGate>) {
        let disarm = Arc::clone(&gate);
        let started = self.later_or_else_under(
            "ardia-approvals-recheck",
            crate::counted::token(),
            APPROVALS_RECHECK,
            move |me| me.recheck_approvals(gate),
            move || disarm.recheck_armed.store(false, Ordering::Release),
        );
        if !started {
            self.control_gate()
                .recheck_armed
                .store(false, Ordering::Release);
        }
    }

    fn recheck_approvals(&self, gate: Arc<ControlGate>) {
        let now_ms = ardia_state::store::now_ms() as f64;
        let seen = gate.approvals_seen_ms.load(Ordering::Relaxed) as f64;
        let cached = self.cached_settings_value(&SettingsQuery::ControlApprovals);
        let shown = now_ms - seen <= APPROVALS_RECHECK.as_millis() as f64 * 2.0;
        let Some(approvals) = cached.filter(|v| shown && timed_approvals(v)) else {
            gate.recheck_armed.store(false, Ordering::Release);
            return;
        };
        if expired_approvals(&approvals, now_ms) {
            self.refresh_settings_values(vec![SettingsQuery::ControlApprovals]);
        }
        self.signal.emit(HostTopics::SYNC);
        self.recheck_approvals_later(gate);
    }
}
