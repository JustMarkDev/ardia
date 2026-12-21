use std::collections::{HashMap, VecDeque};
use std::sync::Arc;

use ardia_engine::ServiceEvent;
use ardia_telemetry::Consent;
use ardia_ui::host_data::HostTopics;
use ardia_ui::window::page_overlays::{ControlCaller, ProgramControl as ProgramControlView};
use parking_lot::Mutex;
use serde_json::{Value, json};

use crate::coordinator::AppCoordinator;
pub use crate::program_control_caller::{TitleUpdate, clean_control_title, parse_control_caller};

pub(crate) const CONTROL_KEY: &str = "cliControl";

#[derive(Debug, Default)]
pub struct ProgramControlBook {
    callers: HashMap<u64, ControlCaller>,
    caller: Option<ControlCaller>,
    runs: u32,
    finished_runs: u64,
    cdp_on: bool,
    cdp_connections: u32,
    writes: Arc<Mutex<ControlWrites>>,
    dismissed: bool,
    seen_control: Option<bool>,
    seen_show_pill: Option<bool>,
    in_flight: u32,
    newest_generation: u64,
    server_state: Option<String>,
    reason: Option<String>,
    stop_reason: Option<String>,
    stop_reason_kept: bool,
    deferred_stop: Option<DeferredStop>,
    drags_ended: DragsEnded,
    statuses_applied: u64,
    last_status: Option<StatusShown>,
}

#[derive(Debug, PartialEq)]
pub enum Reconciled {
    Superseded,
    Unchanged,
    Applied(Applied),
}

#[derive(Debug, PartialEq)]
struct StatusShown {
    state: String,
    connections: u32,
    generation: u64,
    reason: Option<String>,
}

const DRAG_ENDS: [(&str, &str); 3] = [
    ("ownerGone", "stuck_drags_ended_owner_gone"),
    ("debuggerUnowned", "stuck_drags_ended_debugger"),
    ("nativeRefused", "stuck_drags_ended_refused"),
];

#[derive(Clone, Debug, Default, PartialEq, Eq)]
enum SeenPeriod {
    #[default]
    Unseen,
    Period(Option<String>),
}

#[derive(Debug, Default)]
struct DragsEnded {
    seen: [u64; 3],
    period: SeenPeriod,
}

impl DragsEnded {
    fn note(&mut self, totals: Option<&Value>) {
        let Some(totals) = totals.and_then(Value::as_object) else {
            return;
        };
        let consent = ardia_telemetry::counts::consent_in_scope();
        let period = consent.as_ref().map(|c| c.epoch().to_owned());
        let counts = consent.is_some()
            && match &self.period {
                SeenPeriod::Unseen => true,
                SeenPeriod::Period(before) => *before == period,
            };
        self.period = SeenPeriod::Period(period);
        for (seen, (key, field)) in self.seen.iter_mut().zip(DRAG_ENDS) {
            let total = totals.get(key).and_then(Value::as_u64).unwrap_or(0);
            let fresh = total.saturating_sub(*seen);
            *seen = (*seen).max(total);
            if counts {
                ardia_telemetry::counts::add_for(consent.as_ref(), field, fresh);
            }
        }
    }
}

#[derive(Debug, Default)]
pub struct ControlWrites {
    applied_on: Option<bool>,
    queue: VecDeque<Queued>,
    latest_request: u64,
}

impl ControlWrites {
    pub fn committed(&mut self, on: bool, consent: Option<Consent>) -> bool {
        if self.applied_on == Some(on) {
            return false;
        }
        let first = self.applied_on.replace(on).is_none();
        self.latest_request += 1;
        self.queue.push_back(Queued {
            request: self.latest_request,
            on,
            first,
            consent,
        });
        true
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ControlStop {
    pub reason: String,
    pub failure: ControlFailure,
    pub authorised_by: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct DeferredStop {
    stop: ControlStop,
    consent: Option<Consent>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Queued {
    request: u64,
    on: bool,
    first: bool,
    consent: Option<Consent>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ControlSend {
    pub args: Value,
    pub request: u64,
    pub on: bool,
    pub consent: Option<Consent>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Applied {
    pub changed: bool,
    pub note_changed: bool,
    pub stopped_itself: bool,
    pub kept_stop_reason: bool,
    pub stop: Option<ControlStop>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ControlStopKind {
    Policy,
    Listen,
    Deadline,
    Stopped,
    Other,
}

impl ControlStopKind {
    pub fn of(reason: &str) -> ControlStopKind {
        if reason.contains("turned off by your administrator") {
            ControlStopKind::Policy
        } else if reason.starts_with("Couldn't listen") {
            ControlStopKind::Listen
        } else if reason.starts_with("The control server didn't start") {
            ControlStopKind::Deadline
        } else if reason.starts_with("The control server stopped") {
            ControlStopKind::Stopped
        } else {
            ControlStopKind::Other
        }
    }

    pub fn counter(self) -> &'static str {
        match self {
            ControlStopKind::Policy => "cli_control_self_stop_policy",
            ControlStopKind::Listen => "cli_control_self_stop_listen",
            ControlStopKind::Deadline => "cli_control_self_stop_deadline",
            ControlStopKind::Stopped => "cli_control_self_stop_stopped",
            ControlStopKind::Other => "cli_control_self_stop_other",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ControlFailure {
    Policy,
    Listen,
    Stopped,
    DidNotStart,
    Publish,
    NoAnswer,
}

impl ControlFailure {
    pub fn of(reason: &str, from_engine: bool) -> ControlFailure {
        if !from_engine {
            return ControlFailure::NoAnswer;
        }
        let lower = reason.to_ascii_lowercase();
        if lower.contains("organization")
            || lower.contains("policy")
            || lower.contains("administrator")
        {
            ControlFailure::Policy
        } else if lower.contains("listen") {
            ControlFailure::Listen
        } else if lower.contains("didn't start") {
            ControlFailure::DidNotStart
        } else if lower.contains("stopped") {
            ControlFailure::Stopped
        } else {
            ControlFailure::Publish
        }
    }

    pub fn counter(self) -> &'static str {
        match self {
            ControlFailure::Policy => "cli_control_failed_policy",
            ControlFailure::Listen => "cli_control_failed_listen",
            ControlFailure::Stopped => "cli_control_failed_stopped",
            ControlFailure::DidNotStart => "cli_control_failed_timeout",
            ControlFailure::Publish => "cli_control_failed_publish",
            ControlFailure::NoAnswer => "cli_control_failed_no_answer",
        }
    }
}

pub const NO_ANSWER_STATE: &str = "noAnswer";

impl ProgramControlBook {
    pub fn view(&self, show_pill: bool) -> ProgramControlView {
        ProgramControlView {
            connected: self.runs + if self.cdp_on { self.cdp_connections } else { 0 } > 0,
            runs: self.finished_runs,
            caller: self.caller.clone(),
            hidden: self.dismissed || !show_pill,
        }
    }

    pub fn dismiss(&mut self) -> bool {
        !std::mem::replace(&mut self.dismissed, true)
    }

    pub fn settings_seen(&mut self, control_on: bool, show_pill: bool) {
        if self.seen_control == Some(true) && !control_on {
            self.dismissed = false;
        }
        if self.seen_show_pill == Some(false) && show_pill {
            self.dismissed = false;
        }
        self.seen_control = Some(control_on);
        self.seen_show_pill = Some(show_pill);
    }

    pub fn hello(&mut self, connection: u64, caller: Option<ControlCaller>) {
        if let Some(caller) = caller {
            self.callers.insert(connection, caller);
        }
    }

    pub fn note_caller(&mut self, connection: u64) -> bool {
        match self.callers.get(&connection) {
            Some(caller) => {
                self.caller = Some(caller.clone());
                true
            }
            None => false,
        }
    }

    pub fn update_caller(
        &mut self,
        connection: u64,
        caller: Option<ControlCaller>,
        title: TitleUpdate,
    ) -> bool {
        if let Some(mut next) = caller {
            title.apply(&mut next);
            self.callers.insert(connection, next.clone());
            self.caller = Some(next);
            return true;
        }
        if matches!(title, TitleUpdate::Keep) {
            return self.note_caller(connection);
        }
        let Some(existing) = self.callers.get_mut(&connection) else {
            return false;
        };
        title.apply(existing);
        self.caller = Some(existing.clone());
        true
    }

    pub fn begin_run(&mut self, connection: u64) {
        self.note_caller(connection);
        self.runs += 1;
    }

    pub fn end_run(&mut self) {
        self.runs = self.runs.saturating_sub(1);
        self.finished_runs += 1;
    }

    pub fn closed(&mut self, connection: u64) {
        self.callers.remove(&connection);
    }

    pub fn server_changed(&mut self, payload: &Value) -> Applied {
        let may_reconcile = self.in_flight == 0 && self.writes.lock().queue.is_empty();
        self.apply(payload, may_reconcile)
    }

    pub fn statuses_applied(&self) -> u64 {
        self.statuses_applied
    }

    pub fn status_reconciled(&mut self, payload: &Value, applied_before: u64) -> Reconciled {
        if self.statuses_applied != applied_before {
            return Reconciled::Superseded;
        }
        if self.last_status.as_ref() == Some(&self.shown_of(payload)) {
            return Reconciled::Unchanged;
        }
        let applied = self.server_changed(payload);
        if self.statuses_applied == applied_before {
            return Reconciled::Superseded;
        }
        Reconciled::Applied(applied)
    }

    fn shown_of(&self, payload: &Value) -> StatusShown {
        let state = payload
            .get("state")
            .and_then(Value::as_str)
            .unwrap_or("off")
            .to_owned();
        let generation = match payload.get("generation").and_then(Value::as_u64) {
            Some(generation) if state != "external" => generation,
            _ => self.newest_generation,
        };
        StatusShown {
            connections: payload
                .get("connections")
                .and_then(Value::as_u64)
                .unwrap_or(0)
                .min(u64::from(u32::MAX)) as u32,
            reason: payload
                .get("reason")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|reason| !reason.is_empty())
                .map(str::to_owned),
            state,
            generation,
        }
    }

    pub fn in_flight_done(&mut self) {
        self.in_flight = self.in_flight.saturating_sub(1);
    }

    pub fn writes(&self) -> Arc<Mutex<ControlWrites>> {
        self.writes.clone()
    }

    fn latest_request(&self) -> u64 {
        self.writes.lock().latest_request
    }

    pub fn begin_request(&mut self) -> u64 {
        let mut writes = self.writes.lock();
        writes.latest_request += 1;
        self.in_flight += 1;
        writes.latest_request
    }

    pub fn want(&mut self, on: bool, consent: Option<Consent>) -> bool {
        self.writes.lock().committed(on, consent)
    }

    pub fn next_send(&mut self) -> Option<ControlSend> {
        let item = self.writes.lock().queue.pop_front()?;
        if item.on {
            self.stop_reason = None;
        }
        let request = item.request;
        self.in_flight += 1;
        Some(ControlSend {
            args: if item.first && !item.on {
                json!({})
            } else {
                json!({ "on": item.on })
            },
            request,
            on: item.on,
            consent: item.consent,
        })
    }

    fn defer_stop(&mut self, stop: ControlStop, consent: Option<Consent>) {
        if self
            .deferred_stop
            .as_ref()
            .is_some_and(|kept| kept.stop.authorised_by >= stop.authorised_by)
        {
            return;
        }
        self.deferred_stop = Some(DeferredStop { stop, consent });
    }

    fn take_deferred_stop(&mut self) -> Option<DeferredStop> {
        self.deferred_stop.take()
    }

    pub fn settle(&mut self, request: u64, payload: &Value) -> Applied {
        self.in_flight = self.in_flight.saturating_sub(1);
        if request != self.latest_request() {
            return Applied::default();
        }
        self.apply(payload, true)
    }

    fn apply(&mut self, payload: &Value, may_reconcile: bool) -> Applied {
        self.drags_ended.note(payload.get("dragsEnded"));
        let state = payload
            .get("state")
            .and_then(Value::as_str)
            .unwrap_or("off");
        let generation = match payload.get("generation").and_then(Value::as_u64) {
            Some(generation) if state != "external" => generation,
            _ => self.newest_generation,
        };
        if generation < self.newest_generation {
            return Applied::default();
        }
        self.newest_generation = generation;
        self.statuses_applied += 1;
        self.last_status = Some(self.shown_of(payload));
        let on = state == "on";
        let connections = payload
            .get("connections")
            .and_then(Value::as_u64)
            .unwrap_or(0)
            .min(u64::from(u32::MAX)) as u32;
        let reason = payload
            .get("reason")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|reason| !reason.is_empty())
            .map(str::to_owned);
        let changed = on != self.cdp_on || connections != self.cdp_connections;
        let note_before = self.note(true);
        let stop = payload
            .get("reason")
            .and_then(Value::as_str)
            .filter(|raw| {
                may_reconcile && !raw.is_empty() && matches!(state, "off" | NO_ANSWER_STATE)
            })
            .map(|raw| ControlStop {
                reason: raw.to_owned(),
                failure: ControlFailure::of(raw, state != NO_ANSWER_STATE),
                authorised_by: self.latest_request(),
            });
        let stopped_itself = stop.is_some();
        if state != "off" {
            self.stop_reason = None;
        }
        let keeps_stop_reason = reason.is_none() && self.stop_reason.is_some();
        let kept_stop_reason = keeps_stop_reason && !self.stop_reason_kept;
        self.stop_reason_kept |= keeps_stop_reason;
        self.cdp_on = on;
        self.cdp_connections = connections;
        self.server_state = Some(state.to_owned());
        self.reason = reason.or_else(|| self.stop_reason.clone());
        Applied {
            changed,
            note_changed: note_before != self.note(true),
            stopped_itself,
            kept_stop_reason,
            stop,
        }
    }

    pub fn stopping_for_failure(&mut self) {
        self.stop_reason = self.reason.clone();
        self.stop_reason_kept = false;
    }

    pub fn failure(&self) -> Option<ControlFailure> {
        let reason = self.reason.as_deref()?;
        Some(ControlFailure::of(
            reason,
            self.server_state.as_deref() != Some(NO_ANSWER_STATE),
        ))
    }

    pub fn note(&self, control_on: bool) -> Option<String> {
        if self.server_state.as_deref() == Some("external") {
            return Some(
                "Already has a DevTools port from the command line; left as is.".to_owned(),
            );
        }
        if let Some(reason) = &self.reason {
            return Some(reason.clone());
        }
        (control_on && self.cdp_on).then(|| match self.cdp_connections {
            0 => "On. Nothing is connected.".to_owned(),
            1 => "Connected now: 1 session.".to_owned(),
            n => format!("Connected now: {n} sessions."),
        })
    }
}

fn pill_shown(view: &ProgramControlView) -> bool {
    view.connected && !view.hidden
}

fn note_pill_shown(before: &ProgramControlView, after: &ProgramControlView) {
    if !pill_shown(before) && pill_shown(after) {
        ardia_telemetry::counts::count("cli_pill_shows");
    }
}

impl AppCoordinator {
    pub(crate) fn program_control_view(&self) -> ProgramControlView {
        let settings = &self.store().snapshot().settings;
        let show_pill = settings.show_cli_pill;
        self.bridge.lock().program_control.view(show_pill)
    }

    pub(crate) fn dismiss_control_pill_now(&self) {
        if self.with_program_control(ProgramControlBook::dismiss) {
            ardia_telemetry::counts::count("cli_pill_dismissals");
        }
    }

    pub(crate) fn program_control_on(&self) -> bool {
        self.store().snapshot().settings.cli_control
    }

    pub(crate) fn is_control_plugin(&self, name: &str) -> bool {
        name == crate::plugins::v3::CONTROL_PLUGIN
            && self
                .plugins_v3()
                .is_some_and(|manager| manager.owns_official(name))
    }

    pub(crate) fn control_install_request(&self) -> Option<u64> {
        let request = self.bridge.lock().program_control.latest_request();
        (!self.program_control_on()).then_some(request)
    }

    pub(crate) fn enable_control_after_install(&self, request: u64) {
        let plugin_on = self
            .plugins_v3()
            .filter(|manager| manager.safe_mode().is_none())
            .and_then(|manager| manager.official_detail(crate::plugins::v3::CONTROL_PLUGIN))
            .is_some_and(|detail| detail.enabled);
        if !plugin_on {
            log::warn!(
                "Command Line is installed but inactive. Check Settings › Plugins for approval or Safe Mode."
            );
            return;
        }
        if let Err(problem) = self.restore_control(Some(request)) {
            log::warn!("Command Line: couldn't enable control: {problem}");
        }
    }

    pub(crate) fn restore_migrated_control(&self) -> Result<(), String> {
        self.restore_control(None)
    }

    fn restore_control(&self, request: Option<u64>) -> Result<(), String> {
        if !self.program_control_on() {
            let writes = self.bridge.lock().program_control.writes();
            self.store()
                .dispatch_if(
                    ardia_state::Action::InferSettings {
                        patch: ardia_state::settings::SettingsPatch::new().set(CONTROL_KEY, true),
                    },
                    |state| {
                        !state.settings.cli_control
                            && !state.settings_meta.chosen_here(CONTROL_KEY)
                            && request.is_none_or(|id| writes.lock().latest_request == id)
                    },
                )
                .map_err(|problem| problem.to_string())?;
        }
        if self.program_control_on() {
            self.sync_control_server();
        } else {
            log::info!("Command Line: control is off. Turn on Command Line in Settings › Plugins.");
        }
        Ok(())
    }

    pub(crate) fn watch_control_writes(&self) {
        let writes = self.bridge.lock().program_control.writes();
        self.store().on_commit(move |state| {
            let consent = ardia_telemetry::counts::consent_in_scope();
            writes.lock().committed(state.settings.cli_control, consent);
        });
    }

    pub(crate) fn set_control_by_user(&self, on: bool) {
        let _ = self.dispatch_action(ardia_state::Action::UpdateSettings {
            patch: ardia_state::settings::SettingsPatch::new().set(CONTROL_KEY, on),
            from_sync: false,
        });
    }

    #[cfg(test)]
    pub(crate) fn set_control_by_app(&self, on: bool) {
        let _ = self.dispatch_action(ardia_state::Action::InferSettings {
            patch: ardia_state::settings::SettingsPatch::new().set(CONTROL_KEY, on),
        });
    }

    fn commit_app_off(&self, authorised_by: u64) -> bool {
        let writes = self.bridge.lock().program_control.writes();
        let committed = self.store().dispatch_if(
            ardia_state::Action::InferSettings {
                patch: ardia_state::settings::SettingsPatch::new().set(CONTROL_KEY, false),
            },
            |state| state.settings.cli_control && writes.lock().latest_request == authorised_by,
        );
        committed
            .ok()
            .flatten()
            .is_some_and(|outcome| !outcome.changes.is_empty())
    }

    pub(crate) fn with_program_control<T>(
        &self,
        edit: impl FnOnce(&mut ProgramControlBook) -> T,
    ) -> T {
        let before = self.program_control_view();
        let out = edit(&mut self.bridge.lock().program_control);
        let after = self.program_control_view();
        if after != before {
            note_pill_shown(&before, &after);
            self.signal.emit(HostTopics::PAGE);
        }
        out
    }

    pub(crate) fn program_control_note(&self) -> Option<String> {
        #[cfg(any(unix, windows))]
        if let Some(problem) = self.control_socket_problem() {
            return Some(problem);
        }
        let on = self.program_control_on();
        self.bridge.lock().program_control.note(on)
    }

    pub(crate) fn control_server_changed(&self, service: &ServiceEvent) {
        self.apply_control_status(|book| book.server_changed(&service.payload));
        crate::control_ops::offscreen::note_connections(self, &service.payload);
    }

    pub(crate) fn reconcile_control_status(&self) {
        if !self.program_control_on() && !crate::control_ops::offscreen::holds_windows(self) {
            return;
        }
        let Some(engine) = self.engine() else {
            return;
        };
        let applied_before = self.bridge.lock().program_control.statuses_applied();
        let status = engine.call_service("ac_cli_control", "", "{}");
        let weak = self.weak();
        self.spawn(async move {
            let Ok(status) = status.await else {
                return;
            };
            let Some(coordinator) = weak.upgrade() else {
                return;
            };
            let mut outcome = Reconciled::Superseded;
            coordinator.apply_control_status(|book| {
                outcome = book.status_reconciled(&status, applied_before);
                match &outcome {
                    Reconciled::Applied(applied) => applied.clone(),
                    _ => Applied::default(),
                }
            });
            match outcome {
                Reconciled::Superseded => return,
                Reconciled::Unchanged => {}
                Reconciled::Applied(_) => {
                    ardia_telemetry::counts::count("cli_control_status_reconciled")
                }
            }
            crate::control_ops::offscreen::connections_reconciled(&coordinator, &status);
        });
    }

    fn apply_control_status(&self, apply: impl FnOnce(&mut ProgramControlBook) -> Applied) {
        let before = self.program_control_view();
        let applied = apply(&mut self.bridge.lock().program_control);
        #[cfg(test)]
        if applied.stop.is_some() {
            crate::race_lab::control_settled();
        }
        if applied.changed {
            let after = self.program_control_view();
            note_pill_shown(&before, &after);
            self.signal.emit(HostTopics::PAGE);
        }
        if applied.note_changed {
            self.signal.emit(HostTopics::SYNC);
        }
        if applied.kept_stop_reason {
            ardia_telemetry::counts::count("cli_control_failure_notes_kept");
        }
        if let Some(stop) = applied.stop
            && self.program_control_on()
        {
            if self.is_shutting_down() {
                let consent = ardia_telemetry::counts::consent_in_scope();
                self.bridge.lock().program_control.defer_stop(stop, consent);
            } else {
                self.stop_itself(&stop);
            }
        }
    }

    fn stop_itself(&self, stop: &ControlStop) {
        if !self.commit_app_off(stop.authorised_by) {
            return;
        }
        log::warn!(
            "control: turned off because the engine's control server failed: {}",
            stop.reason
        );
        ardia_telemetry::counts::count("cli_control_failures");
        ardia_telemetry::counts::count(stop.failure.counter());
        ardia_telemetry::counts::count(ControlStopKind::of(&stop.reason).counter());
        self.bridge.lock().program_control.stopping_for_failure();
        self.sync_control_server();
    }

    pub(crate) fn control_quit_cancelled(&self) {
        let deferred = self.bridge.lock().program_control.take_deferred_stop();
        if let Some(stop) = deferred
            && self.program_control_on()
        {
            ardia_telemetry::counts::counting_under(stop.consent, || self.stop_itself(&stop.stop));
        }
    }

    pub(crate) fn sync_control_server(&self) {
        let on = self.program_control_on();
        let show_pill = self.store().snapshot().settings.show_cli_pill;
        self.with_program_control(|book| book.settings_seen(on, show_pill));
        if on && let Some(me) = self.weak().upgrade() {
            let _ = me.ensure_control_socket();
        }
        self.sync_remote_control_host();
        if !self.on_main_thread() {
            self.post(|coordinator| coordinator.sync_control_server());
            return;
        }
        let Some(engine) = self.engine().filter(|engine| engine.is_started()) else {
            return;
        };
        loop {
            let next = self.bridge.lock().program_control.next_send();
            let Some(send) = next else {
                break;
            };
            self.send_control(&engine, send);
        }
    }

    pub(crate) fn send_control(
        &self,
        engine: &std::sync::Arc<dyn ardia_engine::BrowserEngine>,
        send: ControlSend,
    ) {
        if !send.on {
            ardia_telemetry::counts::counting_under(send.consent.clone(), || {
                self.retire_control_programs()
            });
        }
        let ControlSend {
            args,
            request,
            consent,
            ..
        } = send;
        let call = engine.call_service("ac_cli_control", "", &args.to_string());
        let weak = self.weak();
        self.spawn(async move {
            let status = match call.await {
                Ok(status) => status,
                Err(
                    ardia_engine::EngineError::Cancelled
                    | ardia_engine::EngineError::MissingService(_)
                    | ardia_engine::EngineError::Unsupported(_),
                ) => Value::Null,
                Err(ardia_engine::EngineError::Service { message, .. })
                    if ardia_engine::engine_api::is_unsupported_reply(&message) =>
                {
                    Value::Null
                }
                Err(problem) => json!({
                    "state": NO_ANSWER_STATE,
                    "connections": 0,
                    "reason": problem.to_string(),
                }),
            };
            let Some(coordinator) = weak.upgrade() else {
                return;
            };
            if status.is_null() {
                coordinator.bridge.lock().program_control.in_flight_done();
                return;
            }
            ardia_telemetry::counts::counting_under(consent, || {
                coordinator.apply_control_status(|book| book.settle(request, &status))
            });
        });
    }

    pub(crate) fn stop_program_control_now(&self) {
        self.set_control_by_user(false);
        self.sync_control_server();
    }
}

#[cfg(test)]
#[path = "program_control_recovery.rs"]
mod recovery;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::program_control_caller::{MAX_NAME, MAX_TITLE};

    #[test]
    fn drags_the_engine_ended_count_once_from_its_running_totals_like_the_old_app() {
        let _started = crate::telemetry::test_client::start(true);
        let consent = ardia_telemetry::consent_now();
        let status = |owner: u64, debugger: u64, refused: u64| {
            json!({
                "state": "on",
                "connections": 0,
                "dragsEnded": {
                    "ownerGone": owner,
                    "debuggerUnowned": debugger,
                    "nativeRefused": refused,
                    "sourceGone": 7,
                },
            })
        };
        let mut book = ProgramControlBook::default();
        book.server_changed(&status(1, 0, 2));
        book.server_changed(&status(1, 0, 2));
        book.server_changed(&status(3, 1, 2));
        book.server_changed(&json!({ "state": "on", "connections": 0 }));
        ardia_telemetry::counts::counting_under(None, || {
            book.server_changed(&status(4, 1, 2));
        });
        book.server_changed(&status(5, 1, 2));
        book.server_changed(&status(6, 1, 3));
        let counts = ardia_telemetry::counts::take(consent.as_ref());
        let field = |name: &str| counts.get(name).and_then(Value::as_u64).unwrap_or(0);
        assert_eq!(field("stuck_drags_ended_owner_gone"), 4, "{counts:?}");
        assert_eq!(field("stuck_drags_ended_debugger"), 1);
        assert_eq!(field("stuck_drags_ended_refused"), 3);
        assert!(!counts.contains_key("stuck_drags_ended_source_gone"));
    }

    #[test]
    fn callers_are_cleaned_like_the_old_app() {
        let caller = parse_control_caller(
            &json!({ "name": "  Claude\u{200B}  Code\n", "app": "/Applications/Claude.app" }),
        )
        .expect("a caller");
        assert_eq!(caller.name, "Claude Code");
        assert_eq!(caller.app.as_deref(), Some("/Applications/Claude.app"));
        let nested = parse_control_caller(&json!({ "name": "x", "app": "/A.app/Contents/B.app" }))
            .expect("a caller");
        assert_eq!(nested.app, None);
        assert_eq!(
            parse_control_caller(&json!({ "name": "x", "app": "/a/../b.app" })).and_then(|c| c.app),
            None
        );
        assert!(parse_control_caller(&json!({ "name": "   " })).is_none());
        let long = "a".repeat(60);
        assert_eq!(
            parse_control_caller(&json!({ "name": long }))
                .expect("a caller")
                .name
                .len(),
            MAX_NAME
        );
        let by_agent = parse_control_caller(
            &json!({ "agent": "claude-code", "title": "  Settings\u{200B}  QA\n" }),
        )
        .expect("agent caller");
        assert_eq!(by_agent.name, "Claude Code");
        assert_eq!(by_agent.title.as_deref(), Some("Settings QA"));
        let long_title = "t".repeat(120);
        assert_eq!(
            parse_control_caller(&json!({ "agent": "t3-code", "title": long_title }))
                .expect("long title")
                .title
                .as_deref()
                .map(str::len),
            Some(MAX_TITLE)
        );
    }

    #[test]
    fn caller_updates_task_title_without_reconnecting() {
        let mut book = ProgramControlBook::default();
        book.hello(
            7,
            parse_control_caller(&json!({ "agent": "codex", "title": "First pass" })),
        );
        assert!(book.note_caller(7));
        assert_eq!(
            book.view(true)
                .caller
                .as_ref()
                .and_then(|c| c.title.as_deref()),
            Some("First pass")
        );
        assert!(book.update_caller(7, None, TitleUpdate::Set("Checkout QA".into())));
        assert_eq!(
            book.view(true)
                .caller
                .as_ref()
                .and_then(|c| c.title.as_deref()),
            Some("Checkout QA")
        );
        assert!(book.update_caller(7, None, TitleUpdate::Clear));
        assert_eq!(
            book.view(true)
                .caller
                .as_ref()
                .and_then(|c| c.title.as_deref()),
            None
        );
    }

    #[test]
    fn the_pill_counts_runs_and_live_devtools_connections() {
        let mut book = ProgramControlBook::default();
        assert!(!book.view(true).connected);
        book.hello(1, parse_control_caller(&json!({ "name": "Agent" })));
        book.begin_run(1);
        let view = book.view(true);
        assert!(view.connected);
        assert_eq!(view.caller.expect("caller").name, "Agent");
        book.end_run();
        assert!(!book.view(true).connected);
        assert!(
            book.server_changed(&json!({ "state": "on", "connections": 2 }))
                .changed
        );
        assert!(book.view(true).connected);
        assert!(
            book.server_changed(&json!({ "state": "off", "connections": 2 }))
                .changed
        );
        assert!(!book.view(true).connected);
        let send = |book: &mut ProgramControlBook, on: bool| {
            book.want(on, None)
                .then(|| book.next_send().expect("a queued send").args)
        };
        assert_eq!(send(&mut book, true), Some(json!({ "on": true })));
        assert_eq!(send(&mut book, true), None);
        assert_eq!(send(&mut book, false), Some(json!({ "on": false })));
        let mut fresh = ProgramControlBook::default();
        assert_eq!(send(&mut fresh, false), Some(json!({})));
        book.closed(1);
        assert!(!book.note_caller(1));
    }

    #[test]
    fn dismissing_hides_the_pill_until_control_or_the_setting_turns_it_back() {
        let mut book = ProgramControlBook::default();
        book.settings_seen(true, true);
        assert!(!book.view(true).hidden);
        assert!(book.dismiss());
        assert!(!book.dismiss());
        assert!(book.view(true).hidden);
        book.settings_seen(true, true);
        assert!(book.view(true).hidden);
        book.settings_seen(false, true);
        assert!(!book.view(true).hidden);
        book.settings_seen(true, true);
        book.dismiss();
        book.settings_seen(true, false);
        assert!(book.view(false).hidden);
        book.settings_seen(true, true);
        assert!(!book.view(true).hidden);
        assert!(book.view(false).hidden);
    }

    #[test]
    fn only_the_latest_request_decides_and_a_confirmed_failure_turns_control_off() {
        let policy = "Remote debugging is turned off by your administrator.";
        let mut book = ProgramControlBook::default();
        let first = book.begin_request();
        let second = book.begin_request();
        let stale = book.settle(
            first,
            &json!({ "state": "off", "reason": policy, "generation": 1 }),
        );
        assert_eq!(stale, Applied::default());
        assert_eq!(book.note(true), None);
        let during =
            book.server_changed(&json!({ "state": "off", "reason": policy, "generation": 1 }));
        assert!(
            !during.stopped_itself,
            "an event while a request is out never reconciles"
        );
        let settled = book.settle(
            second,
            &json!({ "state": "off", "reason": policy, "generation": 1 }),
        );
        assert!(settled.stopped_itself);
        assert_eq!(book.note(true).as_deref(), Some(policy));
        assert_eq!(book.failure(), Some(ControlFailure::Policy));
        let older =
            book.server_changed(&json!({ "state": "on", "connections": 1, "generation": 0 }));
        assert_eq!(older, Applied::default());
        assert!(!book.view(true).connected);
    }

    #[test]
    fn a_request_the_engine_never_answered_keeps_its_reason() {
        let mut book = ProgramControlBook::default();
        let request = book.begin_request();
        let settled = book.settle(
            request,
            &json!({ "state": NO_ANSWER_STATE, "connections": 0, "reason": "the browser engine hasn't started yet" }),
        );
        assert!(settled.stopped_itself && settled.note_changed);
        assert_eq!(book.failure(), Some(ControlFailure::NoAnswer));
        assert_eq!(
            book.note(false).as_deref(),
            Some("the browser engine hasn't started yet")
        );
    }

    fn coordinator_with_control_engine(
        name: &str,
    ) -> (
        std::sync::Arc<AppCoordinator>,
        std::sync::Arc<ardia_engine::MockBrowserEngine>,
        std::path::PathBuf,
    ) {
        let data = std::env::temp_dir().join(format!(
            "fset3-{name}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or_default()
        ));
        let _ = std::fs::remove_dir_all(&data);
        std::fs::create_dir_all(&data).expect("data dir");
        let mut session = ardia_state::persistence::session::SessionData::fresh(Default::default());
        session.settings.cli_control = false;
        let store = std::sync::Arc::new(ardia_state::BrowserStore::in_memory(
            ardia_state::BrowserState::from_session(session, 1_795_000_000_000),
            ardia_state::ids::IdGen::with_launch("fset3"),
        ));
        let engine = std::sync::Arc::new(ardia_engine::MockBrowserEngine::started());
        let dyn_engine: std::sync::Arc<dyn ardia_engine::BrowserEngine> = engine.clone();
        let app = AppCoordinator::new(
            store,
            dyn_engine,
            crate::coordinator::CoordinatorConfig {
                data_dir: Some(data.clone()),
                scratch: true,
                ..crate::coordinator::CoordinatorConfig::default()
            },
        );
        app.set_waker(|| {});
        app.start();
        (app, engine, data)
    }

    fn pump(app: &AppCoordinator) {
        for _ in 0..12 {
            if app.pump().rounds == 0 && app.poll_parked() == 0 {
                break;
            }
        }
    }

    #[cfg(unix)]
    #[test]
    fn the_command_line_plugin_switch_is_the_control_switch() {
        use std::os::unix::fs::PermissionsExt;
        use std::os::unix::net::UnixStream;

        use futures::task::LocalSpawnExt;

        use crate::plugins::v3::{
            CONTROL_PLUGIN, command_line_archive, command_line_entry, create,
            safe_mode::SafeModeReason,
        };

        let _scope = crate::control_scope::ControlScope::isolated();
        let (app, engine, data) = coordinator_with_control_engine("plugin-switch");
        let ipc = tempfile::tempdir().unwrap();
        let folder = ipc.path().canonicalize().unwrap();
        std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(0o700)).unwrap();
        let socket = folder.join("control.sock");
        app.configure_control_socket(folder, Some(socket.clone()));
        engine.set_service_handler("ac_cli_control", |_, args| {
            let on = args.get("on").and_then(Value::as_bool) == Some(true);
            Ok(json!({ "state": if on { "on" } else { "off" }, "connections": 0, "generation": 1 }))
        });
        pump(&app);
        assert!(!app.program_control_on());
        let host: &dyn ardia_ui::UiHost = app.as_ref();
        host.turn_plugin_on(CONTROL_PLUGIN.into(), String::new());
        assert!(!app.program_control_on());

        let manager = create(&app, &data, true);
        app.plugins_v3.lock().replace(Arc::clone(&manager));
        let archive = command_line_archive("1.0.0", "");
        manager.set_official_catalog(vec![command_line_entry(&archive, None)]);
        let archive_path = data.join("cli.tar.gz");
        std::fs::write(&archive_path, archive).unwrap();
        manager
            .install_official_archive(CONTROL_PLUGIN, &archive_path)
            .unwrap();
        assert!(app.is_control_plugin(CONTROL_PLUGIN));
        assert!(!app.is_control_plugin("another"));
        app.set_control_by_user(true);
        pump(&app);
        let detail = host.plugin_detail(CONTROL_PLUGIN).unwrap();
        assert!(detail.enabled, "control must remain revocable");
        assert!(!detail.active);
        assert!(
            detail.problems.iter().any(|p| p.contains("review")),
            "{detail:?}"
        );
        app.set_control_by_user(false);
        pump(&app);
        let reviewed = detail.access_hash;
        host.turn_plugin_on(CONTROL_PLUGIN.into(), "stale".into());
        assert!(
            !app.program_control_on(),
            "a switch flipped on an older What it gets turns nothing on"
        );

        manager.enter_safe_mode(SafeModeReason::Inspector);
        assert!(
            host.plugin_detail(CONTROL_PLUGIN)
                .unwrap()
                .problems
                .iter()
                .any(|p| p.contains("Safe Mode"))
        );
        host.turn_plugin_on(CONTROL_PLUGIN.into(), reviewed.clone());
        assert!(!app.program_control_on());
        manager.exit_safe_mode().unwrap();

        let pending_install = app.control_install_request().unwrap();
        host.turn_plugin_on("another".into(), reviewed.clone());
        pump(&app);
        assert!(
            !app.program_control_on(),
            "another plugin never turns control on"
        );
        host.turn_plugin_on(CONTROL_PLUGIN.into(), reviewed);
        pump(&app);
        assert!(
            app.program_control_on(),
            "turning Command Line on lets the ardia command in without a second switch"
        );
        assert!(
            app.store()
                .snapshot()
                .settings_meta
                .chosen_here(CONTROL_KEY),
            "the plugin switch is the person's choice"
        );
        app.stop_program_control_now();
        app.enable_control_after_install(pending_install);
        assert!(
            !app.program_control_on(),
            "a later Stop supersedes the install"
        );

        let identity = host.plugin_removal_identity(CONTROL_PLUGIN).unwrap();
        assert!(
            host.remove_confirmed_plugin(CONTROL_PLUGIN, &identity)
                .removed
        );
        assert!(!app.is_control_plugin(CONTROL_PLUGIN));
        let request = app.control_install_request().unwrap();
        manager
            .install_official_archive(CONTROL_PLUGIN, &archive_path)
            .unwrap();
        assert!(manager.turn_on_installed_official(CONTROL_PLUGIN, None));
        std::fs::remove_file(&socket).unwrap();
        app.enable_control_after_install(request);
        pump(&app);
        assert!(!app.program_control_on(), "reinstall respects Stop");
        app.set_control_by_app(false);
        app.enable_control_after_install(app.control_install_request().unwrap());
        pump(&app);
        assert!(app.program_control_on());
        assert!(UnixStream::connect(&socket).is_ok());

        app.stop_program_control_now();
        pump(&app);
        let detail = host.plugin_detail(CONTROL_PLUGIN).unwrap();
        assert!(!detail.enabled);
        std::fs::remove_file(&socket).unwrap();
        host.turn_plugin_on(CONTROL_PLUGIN.into(), detail.access_hash);
        pump(&app);
        assert!(UnixStream::connect(&socket).is_ok());
        assert!(
            app.program_control_on(),
            "Stop followed by On restores control"
        );
        host.turn_plugin_off(CONTROL_PLUGIN.into());
        pump(&app);
        assert!(
            !app.program_control_on(),
            "turning Command Line off shuts control"
        );
        manager.reconcile(CONTROL_PLUGIN).unwrap();
        app.set_control_by_user(true);
        pump(&app);
        let detail = host.plugin_detail(CONTROL_PLUGIN).unwrap();
        assert!(detail.enabled && !detail.active);
        assert!(
            detail.problems.iter().any(|p| p.contains("off and on")),
            "{detail:?}"
        );
        std::fs::remove_file(&socket).unwrap();
        host.turn_plugin_on(CONTROL_PLUGIN.into(), detail.access_hash);
        assert!(UnixStream::connect(&socket).is_ok());

        manager.reconcile(CONTROL_PLUGIN).unwrap();
        assert!(manager.is_running(CONTROL_PLUGIN));
        let mut pool = futures::executor::LocalPool::new();
        let spawner = pool.spawner();
        app.attach_spawner(move |task| spawner.spawn_local(task).unwrap());
        std::fs::remove_file(&socket).unwrap();
        let redelivered = host.install_official_plugin(CONTROL_PLUGIN.into()).unwrap();
        pool.run_until(redelivered).unwrap().unwrap();
        assert!(
            UnixStream::connect(&socket).is_ok(),
            "repair retries the listener"
        );
        app.stop_program_control_now();
        let redelivered = host.install_official_plugin(CONTROL_PLUGIN.into()).unwrap();
        pool.run_until(redelivered).unwrap().unwrap();
        assert!(!app.program_control_on(), "repair respects Stop");
        app.stop_control_socket();
        app.retire_plugins_v3();
        let _ = std::fs::remove_dir_all(&data);
    }

    #[test]
    fn an_unanswered_start_keeps_its_reason_in_the_note_after_the_automatic_off() {
        let _scope = crate::control_scope::ControlScope::isolated();
        let (app, engine, data) = coordinator_with_control_engine("no-answer");
        engine.set_service_handler("ac_cli_control", |_, args| {
            if args.get("on").and_then(Value::as_bool) == Some(true) {
                Err(ardia_engine::EngineError::BadReply("not JSON".to_owned()))
            } else {
                Ok(json!({ "state": "off", "connections": 0, "generation": 0 }))
            }
        });
        pump(&app);
        app.dispatch_action(ardia_state::Action::UpdateSettings {
            patch: ardia_state::settings::SettingsPatch::new().set("cliControl", true),
            from_sync: false,
        })
        .expect("settings");
        app.sync_control_server();
        pump(&app);
        assert!(
            !app.program_control_on(),
            "the failed start turns control off"
        );
        let host: &dyn ardia_ui::UiHost = app.as_ref();
        assert_eq!(
            host.program_control_note().as_deref(),
            Some("the engine sent a reply that couldn't be read: not JSON")
        );
        app.dispatch_action(ardia_state::Action::UpdateSettings {
            patch: ardia_state::settings::SettingsPatch::new().set("cliControl", true),
            from_sync: false,
        })
        .expect("settings");
        engine.set_service_handler("ac_cli_control", |_, args| {
            let on = args.get("on").and_then(Value::as_bool) == Some(true);
            Ok(json!({ "state": if on { "on" } else { "off" }, "connections": 0, "generation": 1 }))
        });
        app.sync_control_server();
        pump(&app);
        assert!(app.program_control_on());
        assert_eq!(
            host.program_control_note().as_deref(),
            Some("On. Nothing is connected.")
        );
        let _ = std::fs::remove_dir_all(&data);
    }

    #[test]
    fn failure_reasons_map_to_a_fixed_set() {
        let of = |reason| ControlFailure::of(reason, true);
        assert_eq!(of("Couldn't listen on 127.0.0.1."), ControlFailure::Listen);
        assert_eq!(of("The control server stopped."), ControlFailure::Stopped);
        assert_eq!(
            of("The control server didn't start."),
            ControlFailure::DidNotStart
        );
        assert_eq!(
            of("Couldn't write ArdiaControl.json."),
            ControlFailure::Publish
        );
        assert_eq!(
            ControlFailure::of("anything", false),
            ControlFailure::NoAnswer
        );
    }

    #[test]
    fn the_advanced_note_reads_like_the_old_row() {
        let mut book = ProgramControlBook::default();
        assert_eq!(book.note(true), None);
        book.server_changed(&json!({ "state": "on", "connections": 0 }));
        assert_eq!(
            book.note(true).as_deref(),
            Some("On. Nothing is connected.")
        );
        assert_eq!(book.note(false), None);
        book.server_changed(&json!({ "state": "on", "connections": 2 }));
        assert_eq!(
            book.note(true).as_deref(),
            Some("Connected now: 2 sessions.")
        );
        book.server_changed(&json!({ "state": "external" }));
        assert_eq!(
            book.note(false).as_deref(),
            Some("Already has a DevTools port from the command line; left as is.")
        );
    }
}
