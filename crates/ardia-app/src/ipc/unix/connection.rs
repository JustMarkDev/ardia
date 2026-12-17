use std::io::{self, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Weak};
use std::time::Duration;

use serde_json::Value;

use super::{IDLE_TIMEOUT, Open};
use crate::control_doorbell::{Grant, refusal_line};
use crate::coordinator::AppCoordinator;
use crate::ipc::ControlError;
use crate::ipc::wire::{self, REQUESTS, answer_wire_parsed_with, read_line, reply};

pub(super) fn serve(
    stream: UnixStream,
    coordinator: &Weak<AppCoordinator>,
    stop: &AtomicBool,
    streams: &Open,
) {
    static CONNECTIONS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    let connection = CONNECTIONS.fetch_add(1, Ordering::Relaxed);
    let Ok(closer) = stream.try_clone() else {
        return;
    };
    if let Ok(copy) = stream.try_clone() {
        streams.lock().insert(connection, copy);
    }
    if stop.load(Ordering::Acquire) {
        streams.lock().remove(&connection);
        return;
    }
    let owner = crate::control_ops::devtools::owner_of(connection);
    let Some(grant) = admit_peer(connection, &stream, coordinator, stop) else {
        streams.lock().remove(&connection);
        return;
    };
    serve_connection(connection, stream, coordinator, stop, grant);
    crate::control_events::closed(connection);
    let _ = closer.shutdown(std::net::Shutdown::Both);
    streams.lock().remove(&connection);
    wire::connection_ended(connection, coordinator, owner);
}

fn admit_peer(
    connection: u64,
    stream: &UnixStream,
    coordinator: &Weak<AppCoordinator>,
    stop: &AtomicBool,
) -> Option<Grant> {
    let coordinator = coordinator.upgrade()?;
    match coordinator.admit_control_peer(connection, stream, stop) {
        Ok(grant) => Some(grant),
        Err(outcome) => {
            if let Some(outcome) = outcome {
                let mut writer = stream;
                let _ = writeln!(writer, "{}", refusal_line(outcome));
            }
            None
        }
    }
}

fn still_approved(coordinator: &Weak<AppCoordinator>, grant: &mut Grant) -> bool {
    grant.until.is_none()
        || coordinator
            .upgrade()
            .is_some_and(|coordinator| coordinator.control_still_approved(grant))
}

pub fn read_timeout(grant: &Grant, now: f64) -> Option<Duration> {
    grant.until.map(|until| {
        Duration::from_secs_f64((until - now).clamp(0.001, IDLE_TIMEOUT.as_secs_f64()))
    })
}

pub fn expired(grant: &Grant, now: f64) -> bool {
    grant.until.is_some_and(|until| until <= now)
}

pub(super) fn now_seconds() -> f64 {
    ardia_state::store::now_ms() as f64 / 1000.0
}

type SharedGrant = Arc<parking_lot::Mutex<Grant>>;

fn write_permit(
    connection: u64,
    coordinator: &Weak<AppCoordinator>,
    grant: &SharedGrant,
    closer: Option<UnixStream>,
) -> crate::control_events::Permit {
    let coordinator = coordinator.clone();
    let grant = grant.clone();
    Arc::new(move || {
        let allowed = coordinator.upgrade().is_some_and(|c| {
            c.control_connection_live(connection) && {
                let mut grant = grant.lock();
                grant.until.is_none() || c.control_still_approved(&mut grant)
            }
        });
        if !allowed && let Some(stream) = &closer {
            let _ = stream.shutdown(std::net::Shutdown::Both);
        }
        allowed
    })
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum AppliedTimeout {
    Unset,
    Set(Option<Duration>),
}

pub struct ExpiringWriter {
    stream: UnixStream,
    grant: SharedGrant,
    coordinator: Weak<AppCoordinator>,
    last_timeout: AppliedTimeout,
}

impl ExpiringWriter {
    pub fn new(stream: UnixStream, grant: Grant, coordinator: Weak<AppCoordinator>) -> Self {
        Self {
            stream,
            grant: Arc::new(parking_lot::Mutex::new(grant)),
            coordinator,
            last_timeout: AppliedTimeout::Unset,
        }
    }

    fn cut(&self) -> io::Error {
        ardia_telemetry::counts::count("cli_socket_writes_cut_at_expiry");
        let _ = self.stream.shutdown(std::net::Shutdown::Both);
        io::Error::new(
            io::ErrorKind::TimedOut,
            "the program's approval ran out while Ardia waited for it to read",
        )
    }
}

impl Write for ExpiringWriter {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        loop {
            let timeout = read_timeout(&self.grant.lock(), now_seconds());
            if self.last_timeout != AppliedTimeout::Set(timeout) {
                self.stream.set_write_timeout(timeout)?;
                self.last_timeout = AppliedTimeout::Set(timeout);
            }
            match self.stream.write(bytes) {
                Err(problem)
                    if matches!(
                        problem.kind(),
                        io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                    ) && timeout.is_some() =>
                {
                    let mut grant = self.grant.lock();
                    if !expired(&grant, now_seconds())
                        || still_approved(&self.coordinator, &mut grant)
                    {
                        continue;
                    }
                    drop(grant);
                    return Err(self.cut());
                }
                other => return other,
            }
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        self.stream.flush()
    }
}

const MAX_IN_FLIGHT: usize = 32;

type InFlight = Arc<(parking_lot::Mutex<usize>, parking_lot::Condvar)>;

struct InFlightSlot(InFlight);

impl InFlightSlot {
    fn take(in_flight: &InFlight) -> Self {
        *in_flight.0.lock() += 1;
        Self(in_flight.clone())
    }
}

impl Drop for InFlightSlot {
    fn drop(&mut self) {
        let (lock, cvar) = &*self.0;
        let mut count = lock.lock();
        *count = count.saturating_sub(1);
        cvar.notify_all();
    }
}

fn still_approved_shared(coordinator: &Weak<AppCoordinator>, grant: &SharedGrant) -> bool {
    still_approved(coordinator, &mut grant.lock())
}

fn serial_method(method: &str) -> bool {
    crate::control_protocol::mutates(method)
        || matches!(
            method,
            "hello"
                | "caller"
                | "subscribe"
                | "tabs.hold"
                | "tabs.release"
                | "devtools.attach"
                | "devtools.detach"
                | "devtools.perfTrace"
        )
}

#[cfg(test)]
pub(super) fn serial_request(line: &[u8]) -> bool {
    crate::control_protocol::parse_request(line)
        .map_or(true, |request| serial_method(&request.method))
}

#[derive(Clone)]
struct Replier {
    connection: u64,
    coordinator: Weak<AppCoordinator>,
    grant: SharedGrant,
    writer: crate::control_events::Writer,
    permit: crate::control_events::Permit,
}

impl Replier {
    fn live(&self) -> bool {
        self.coordinator
            .upgrade()
            .is_some_and(|c| c.control_connection_live(self.connection))
            && still_approved_shared(&self.coordinator, &self.grant)
    }

    fn answer_parsed(
        &self,
        request: u64,
        parsed: Result<crate::control_protocol::Request, (Value, ControlError)>,
        peer: Option<&UnixStream>,
    ) -> bool {
        let _counting = crate::counted::carried().enter();
        let peer_state = || match peer {
            Some(stream) if crate::control_doorbell::peer_left(stream) => {
                if crate::control_doorbell::peer_hung_up(stream) {
                    wire::Peer::Gone
                } else {
                    wire::Peer::DoneWriting
                }
            }
            _ => wire::Peer::Here,
        };
        let answer = answer_wire_parsed_with(
            self.connection,
            request,
            parsed,
            &self.coordinator,
            Some(&peer_state),
        );
        if !self.live()
            || !crate::control_events::write_permitted(&self.writer, &*self.permit, &answer)
        {
            return false;
        }
        crate::control_events::after_reply(self.connection, request);
        true
    }
}

struct InFlightGate<'a> {
    replier: &'a Replier,
    stop: &'a AtomicBool,
    in_flight: &'a InFlight,
    broken: &'a AtomicBool,
}

impl InFlightGate<'_> {
    fn wait_until_at_most(&self, most: usize) -> bool {
        let (lock, cvar) = &**self.in_flight;
        loop {
            let mut count = lock.lock();
            if self.broken.load(Ordering::Acquire) || self.stop.load(Ordering::Acquire) {
                return false;
            }
            if *count <= most {
                return true;
            }
            let _ = cvar.wait_for(&mut count, Duration::from_millis(200));
            let still_waiting = *count > most;
            drop(count);
            if still_waiting && !self.replier.live() {
                return false;
            }
        }
    }
}

fn serve_connection(
    connection: u64,
    stream: UnixStream,
    coordinator: &Weak<AppCoordinator>,
    stop: &AtomicBool,
    grant: Grant,
) {
    let Ok(writer) = stream.try_clone() else {
        return;
    };
    let writer = ExpiringWriter::new(writer, grant, coordinator.clone());
    let shared = writer.grant.clone();
    let writer: crate::control_events::Writer = Arc::new(parking_lot::Mutex::new(Box::new(writer)));
    let permit = write_permit(connection, coordinator, &shared, stream.try_clone().ok());
    crate::control_events::connected_with(connection, writer.clone(), permit.clone());
    let timeouts = stream.try_clone().ok();
    let replier = Replier {
        connection,
        coordinator: coordinator.clone(),
        grant: shared.clone(),
        writer: writer.clone(),
        permit: permit.clone(),
    };
    let in_flight: InFlight = Arc::new((parking_lot::Mutex::new(0), parking_lot::Condvar::new()));
    let broken = Arc::new(AtomicBool::new(false));
    let gate = InFlightGate {
        replier: &replier,
        stop,
        in_flight: &in_flight,
        broken: &broken,
    };
    let mut reader = BufReader::new(stream);
    let mut line = Vec::new();
    loop {
        if stop.load(Ordering::Acquire) || broken.load(Ordering::Acquire) {
            break;
        }
        if let Some(stream) = &timeouts {
            let _ = stream.set_read_timeout(read_timeout(&shared.lock(), now_seconds()));
        }
        match read_line(&mut reader, &mut line) {
            Ok(true) => {}
            Ok(false) => break,
            Err(problem)
                if matches!(
                    problem.kind(),
                    io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                ) =>
            {
                let mut grant = shared.lock();
                if !expired(&grant, now_seconds()) || still_approved(coordinator, &mut grant) {
                    continue;
                }
                return;
            }
            Err(problem) => {
                if problem.kind() == io::ErrorKind::InvalidData {
                    let _ = gate.wait_until_at_most(0);
                    let answer = reply(
                        Value::Null,
                        Err(ControlError::new("bad_request", problem.to_string())),
                    );
                    let _ = crate::control_events::write_permitted(
                        &writer,
                        &*permit,
                        &answer.to_string(),
                    );
                }
                return;
            }
        }
        let raw = std::mem::take(&mut line);
        let payload = raw.trim_ascii();
        if payload.is_empty() {
            continue;
        }
        if !still_approved_shared(coordinator, &shared) {
            return;
        }
        let request = REQUESTS.fetch_add(1, Ordering::Relaxed);
        let parsed = crate::control_protocol::parse_request(payload);
        let is_serial = parsed
            .as_ref()
            .map_or(true, |req| serial_method(&req.method));
        if is_serial {
            if !gate.wait_until_at_most(0)
                || !replier.answer_parsed(request, parsed, timeouts.as_ref())
            {
                return;
            }
            continue;
        }
        if !gate.wait_until_at_most(MAX_IN_FLIGHT - 1) {
            return;
        }
        let slot = InFlightSlot::take(&in_flight);
        let worker = replier.clone();
        let worker_broken = broken.clone();
        let worker_peer = timeouts.as_ref().and_then(|s| s.try_clone().ok());
        let carried = crate::counted::carried();
        let scope = crate::control_scope::ControlScope::current();
        let mut fallback = Some(parsed);
        let spawned = if let Some(worker_parsed) = fallback.take() {
            let result = std::thread::Builder::new()
                .name("ardia-ipc-req".into())
                .spawn(move || {
                    let _counting = carried.enter();
                    let _slot = slot;
                    let _scope = scope.enter();
                    if !worker.answer_parsed(request, worker_parsed, worker_peer.as_ref()) {
                        worker_broken.store(true, Ordering::Release);
                        if let Some(stream) = worker_peer {
                            let _ = stream.shutdown(std::net::Shutdown::Both);
                        }
                    }
                });
            if result.is_err() {
                fallback = Some(crate::control_protocol::parse_request(payload));
            }
            result
        } else {
            unreachable!()
        };
        if spawned.is_err()
            && !replier.answer_parsed(
                request,
                fallback.expect("parsed fallback"),
                timeouts.as_ref(),
            )
        {
            return;
        }
    }
    if !broken.load(Ordering::Acquire) && !stop.load(Ordering::Acquire) {
        let _ = gate.wait_until_at_most(0);
    }
}
