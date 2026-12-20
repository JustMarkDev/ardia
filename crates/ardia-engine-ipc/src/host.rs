use std::collections::VecDeque;
use std::io::{self, Write};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, SyncSender, TryRecvError, TrySendError, sync_channel};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use crate::client::{EngineClient, HostSide, OutboundCommand, connect};
use crate::epoch::{EngineEpoch, Stamped};
use crate::frame::FrameReader;
use crate::message::{EngineEvent, EngineMessage, LossReason, ShellMessage};
use crate::process::{EngineChannel, EngineLaunch, EngineProcess};
use crate::supervisor::{
    KillReason, Supervisor, SupervisorAction, SupervisorConfig, SupervisorInput, SupervisorState,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HostConfig {
    pub supervisor: SupervisorConfig,
    pub command_capacity: usize,
    pub event_capacity: usize,
    pub backlog_capacity: usize,
    pub writer_capacity: usize,
    pub poll_interval: Duration,
}

impl Default for HostConfig {
    fn default() -> Self {
        Self {
            supervisor: SupervisorConfig::default(),
            command_capacity: 256,
            event_capacity: 1024,
            backlog_capacity: 4096,
            writer_capacity: 256,
            poll_interval: Duration::from_millis(2),
        }
    }
}

const MAX_PENDING_LIFECYCLE: usize = 256;
const DELIVERY_RETRY: Duration = Duration::from_millis(1);

#[derive(Clone, Copy)]
struct Clock {
    origin: Instant,
}

impl Clock {
    fn now_ms(self) -> u64 {
        u64::try_from(self.origin.elapsed().as_millis()).unwrap_or(u64::MAX)
    }
}

#[derive(Default)]
struct Shared {
    stop: AtomicBool,
    engine_pid: AtomicU32,
    restarts: AtomicU64,
    io_threads: Arc<AtomicUsize>,
}

#[derive(Clone)]
pub struct IoThreads {
    live: Arc<AtomicUsize>,
}

impl IoThreads {
    pub fn live(&self) -> usize {
        self.live.load(Ordering::Acquire)
    }
}

struct LiveThread {
    live: Arc<AtomicUsize>,
}

impl LiveThread {
    fn enter(live: &Arc<AtomicUsize>) -> Self {
        live.fetch_add(1, Ordering::AcqRel);
        Self {
            live: Arc::clone(live),
        }
    }
}

impl Drop for LiveThread {
    fn drop(&mut self) {
        self.live.fetch_sub(1, Ordering::AcqRel);
    }
}

pub struct EngineHost {
    shared: Arc<Shared>,
    driver: Option<JoinHandle<()>>,
}

impl EngineHost {
    pub fn start(
        launch: EngineLaunch,
        config: HostConfig,
    ) -> io::Result<(EngineHost, EngineClient)> {
        let (mut client, side) =
            connect(config.command_capacity.max(1), config.event_capacity.max(1));
        let shared = Arc::new(Shared::default());
        let driver_shared = Arc::clone(&shared);
        let driver = thread::Builder::new()
            .name("ardia-engine-supervisor".into())
            .spawn(move || {
                Driver::new(launch, config, side, driver_shared).run();
            })?;
        client.wake_with(driver.thread().clone());
        Ok((
            EngineHost {
                shared,
                driver: Some(driver),
            },
            client,
        ))
    }

    pub fn engine_pid(&self) -> Option<u32> {
        Some(self.shared.engine_pid.load(Ordering::Acquire)).filter(|&pid| pid != 0)
    }

    pub fn io_threads(&self) -> IoThreads {
        IoThreads {
            live: Arc::clone(&self.shared.io_threads),
        }
    }

    pub fn total_restarts(&self) -> u64 {
        self.shared.restarts.load(Ordering::Acquire)
    }

    pub fn shutdown(mut self) {
        self.stop_and_join();
    }

    fn stop_and_join(&mut self) {
        self.shared.stop.store(true, Ordering::Release);
        if let Some(driver) = self.driver.as_ref() {
            driver.thread().unpark();
        }
        if let Some(driver) = self.driver.take()
            && driver.join().is_err()
        {
            log::error!("engine ipc: the supervisor thread panicked");
        }
    }
}

impl Drop for EngineHost {
    fn drop(&mut self) {
        self.stop_and_join();
    }
}

struct Generation {
    epoch: EngineEpoch,
    process: EngineProcess,
    outbox: SyncSender<Vec<u8>>,
    last_frame_ms: Arc<AtomicU64>,
    seen_frame_ms: u64,
    dropped: Arc<AtomicU64>,
    cancelled: Arc<AtomicBool>,
}

struct Driver {
    launch: EngineLaunch,
    config: HostConfig,
    clock: Clock,
    supervisor: Supervisor,
    commands: Receiver<OutboundCommand>,
    events: SyncSender<Stamped<EngineEvent>>,
    published_epoch: Arc<AtomicU64>,
    shared: Arc<Shared>,
    generation: Option<Generation>,
    stalled: Option<Vec<u8>>,
    heartbeat_nonce: u64,
    shutdown_requested: bool,
    last_loss: Option<LossReason>,
    lifecycle: SyncSender<Stamped<EngineEvent>>,
    pending_lifecycle: VecDeque<Stamped<EngineEvent>>,
}

impl Driver {
    fn new(launch: EngineLaunch, config: HostConfig, side: HostSide, shared: Arc<Shared>) -> Self {
        Self {
            launch,
            config,
            clock: Clock {
                origin: Instant::now(),
            },
            supervisor: Supervisor::new(config.supervisor),
            commands: side.commands,
            events: side.events,
            published_epoch: side.published_epoch,
            shared,
            generation: None,
            stalled: None,
            heartbeat_nonce: 0,
            shutdown_requested: false,
            last_loss: None,
            lifecycle: side.lifecycle,
            pending_lifecycle: VecDeque::new(),
        }
    }

    fn run(mut self) {
        self.feed(SupervisorInput::Start);
        while !self.supervisor.state().is_terminal() {
            if !self.shutdown_requested && self.shared.stop.load(Ordering::Acquire) {
                self.shutdown_requested = true;
                self.feed(SupervisorInput::Shutdown);
                continue;
            }
            self.pump_commands();
            self.observe_generation();
            self.feed(SupervisorInput::Tick);
            self.flush_lifecycle();
        }
        if let Some(mut generation) = self.generation.take() {
            self.teardown(&mut generation);
        }
        self.shared.engine_pid.store(0, Ordering::Release);
    }

    fn pump_commands(&mut self) {
        if let Some(bytes) = self.stalled.take() {
            self.forward(bytes);
        }
        while self.stalled.is_none() && self.engine_takes_commands() {
            match self.commands.try_recv() {
                Ok(outbound) => self.forward_command(outbound),
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    self.shared.stop.store(true, Ordering::Release);
                    break;
                }
            }
        }
        thread::park_timeout(self.config.poll_interval);
    }

    fn engine_takes_commands(&self) -> bool {
        self.generation.is_some()
            && matches!(
                self.supervisor.state(),
                SupervisorState::Starting { .. } | SupervisorState::Running { .. }
            )
    }

    fn forward_command(&mut self, outbound: OutboundCommand) {
        match (ShellMessage::Command {
            seq: outbound.seq.0,
            command: outbound.command,
        })
        .to_frame()
        {
            Ok(bytes) => self.forward(bytes),
            Err(error) => log::warn!("engine ipc: dropping command {}: {error}", outbound.seq.0),
        }
    }

    fn forward(&mut self, bytes: Vec<u8>) {
        let Some(generation) = self.generation.as_ref() else {
            return;
        };
        match generation.outbox.try_send(bytes) {
            Ok(()) | Err(TrySendError::Disconnected(_)) => {}
            Err(TrySendError::Full(bytes)) => self.stalled = Some(bytes),
        }
    }

    fn observe_generation(&mut self) {
        let Some(generation) = self.generation.as_mut() else {
            return;
        };
        let epoch = generation.epoch;
        let last_frame_ms = generation.last_frame_ms.load(Ordering::Acquire);
        let alive = last_frame_ms > generation.seen_frame_ms;
        generation.seen_frame_ms = last_frame_ms;
        let dropped = generation.dropped.swap(0, Ordering::AcqRel);
        let exited = generation.process.has_exited().unwrap_or(true);
        if dropped > 0 {
            self.emit(epoch, EngineEvent::Overflowed { dropped });
        }
        if alive {
            self.feed(SupervisorInput::Alive { epoch });
        }
        if exited {
            self.feed(SupervisorInput::Exited { epoch });
        }
    }

    fn feed(&mut self, input: SupervisorInput) {
        let action = self.supervisor.step(self.clock.now_ms(), input);
        self.shared
            .restarts
            .store(self.supervisor.total_restarts(), Ordering::Release);
        self.apply(action);
    }

    fn apply(&mut self, action: SupervisorAction) {
        match action {
            SupervisorAction::None => {}
            SupervisorAction::Spawn { epoch } => self.spawn(epoch),
            SupervisorAction::SendHeartbeat { epoch } => {
                self.heartbeat_nonce = self.heartbeat_nonce.wrapping_add(1);
                self.send_control(
                    epoch,
                    &ShellMessage::Heartbeat {
                        nonce: self.heartbeat_nonce,
                    },
                );
            }
            SupervisorAction::RequestShutdown { epoch } => {
                self.send_control(epoch, &ShellMessage::Shutdown)
            }
            SupervisorAction::Kill { epoch, reason } => {
                if let Some(mut generation) = self
                    .generation
                    .take_if(|generation| generation.epoch == epoch)
                {
                    self.teardown(&mut generation);
                }
                self.stalled = None;
                if let Some(reason) = loss_reason(reason) {
                    self.last_loss = Some(reason);
                    self.emit(epoch, EngineEvent::Lost { reason });
                }
            }
        }
    }

    fn send_control(&mut self, epoch: EngineEpoch, message: &ShellMessage) {
        let Some(generation) = self
            .generation
            .as_ref()
            .filter(|generation| generation.epoch == epoch)
        else {
            return;
        };
        if let Ok(bytes) = message.to_frame() {
            let _ignored_when_full = generation.outbox.try_send(bytes);
        }
    }

    fn spawn(&mut self, epoch: EngineEpoch) {
        self.published_epoch.store(epoch.get(), Ordering::Release);
        self.stalled = None;
        match EngineProcess::spawn(&self.launch, epoch) {
            Ok((process, channel)) => {
                self.shared
                    .engine_pid
                    .store(process.id(), Ordering::Release);
                let replacing = self.last_loss.take();
                self.emit(epoch, EngineEvent::Started { replacing });
                let generation = self.wire(epoch, process, channel);
                self.generation = Some(generation);
            }
            Err(error) => {
                log::error!(
                    "engine ipc: spawning engine epoch {} failed: {error}",
                    epoch.get()
                );
                self.feed(SupervisorInput::Exited { epoch });
                self.last_loss = Some(LossReason::SpawnFailed);
            }
        }
    }

    fn wire(
        &self,
        epoch: EngineEpoch,
        process: EngineProcess,
        channel: EngineChannel,
    ) -> Generation {
        let (outbox, inbox) = sync_channel::<Vec<u8>>(self.config.writer_capacity.max(1));
        let last_frame_ms = Arc::new(AtomicU64::new(0));
        let EngineChannel { reader, writer } = channel;
        let writer_name = format!("ardia-engine-writer-{}", epoch.get());
        if let Err(error) = thread::Builder::new().name(writer_name).spawn({
            let live = LiveThread::enter(&self.shared.io_threads);
            move || {
                let _live = live;
                write_loop(inbox, writer);
            }
        }) {
            log::error!(
                "engine ipc: starting the writer for epoch {} failed: {error}",
                epoch.get()
            );
        }
        let dropped = Arc::new(AtomicU64::new(0));
        let cancelled = Arc::new(AtomicBool::new(false));
        let (backlog, pending) =
            sync_channel::<Stamped<EngineEvent>>(self.config.backlog_capacity.max(1));
        let intake = Intake {
            epoch,
            backlog,
            last_frame_ms: Arc::clone(&last_frame_ms),
            dropped: Arc::clone(&dropped),
            clock: self.clock,
        };
        let reader_name = format!("ardia-engine-reader-{}", epoch.get());
        if let Err(error) = thread::Builder::new().name(reader_name).spawn({
            let live = LiveThread::enter(&self.shared.io_threads);
            move || {
                let _live = live;
                read_loop(reader, intake);
            }
        }) {
            log::error!(
                "engine ipc: starting the reader for epoch {} failed: {error}",
                epoch.get()
            );
        }
        let events = self.events.clone();
        let stop = Arc::clone(&cancelled);
        let delivery_name = format!("ardia-engine-delivery-{}", epoch.get());
        if let Err(error) = thread::Builder::new().name(delivery_name).spawn({
            let live = LiveThread::enter(&self.shared.io_threads);
            move || {
                let _live = live;
                deliver_loop(pending, events, stop);
            }
        }) {
            log::error!(
                "engine ipc: starting the delivery for epoch {} failed: {error}",
                epoch.get()
            );
        }
        Generation {
            epoch,
            process,
            outbox,
            last_frame_ms,
            seen_frame_ms: 0,
            dropped,
            cancelled,
        }
    }

    fn teardown(&self, generation: &mut Generation) {
        generation.cancelled.store(true, Ordering::Release);
        if let Err(error) = generation.process.kill_tree() {
            log::warn!(
                "engine ipc: tearing down engine epoch {} failed: {error}",
                generation.epoch.get()
            );
        }
        self.shared.engine_pid.store(0, Ordering::Release);
    }

    fn emit(&mut self, epoch: EngineEpoch, value: EngineEvent) {
        if self.pending_lifecycle.len() >= MAX_PENDING_LIFECYCLE {
            self.pending_lifecycle.pop_front();
            log::warn!(
                "engine ipc: the UI has not polled through {MAX_PENDING_LIFECYCLE} engine lifecycle changes; the oldest was dropped"
            );
        }
        self.pending_lifecycle.push_back(Stamped { epoch, value });
        self.flush_lifecycle();
    }

    fn flush_lifecycle(&mut self) {
        while let Some(next) = self.pending_lifecycle.pop_front() {
            match self.lifecycle.try_send(next) {
                Ok(()) => {}
                Err(TrySendError::Full(next)) => {
                    self.pending_lifecycle.push_front(next);
                    return;
                }
                Err(TrySendError::Disconnected(_)) => {
                    self.pending_lifecycle.clear();
                    return;
                }
            }
        }
    }
}

fn loss_reason(reason: KillReason) -> Option<LossReason> {
    match reason {
        KillReason::Exited => Some(LossReason::Crashed),
        KillReason::Hung => Some(LossReason::Hung),
        KillReason::StartupTimeout => Some(LossReason::StartupTimeout),
        KillReason::Shutdown | KillReason::ShutdownTimeout => None,
    }
}

fn write_loop(inbox: Receiver<Vec<u8>>, mut writer: Box<dyn Write + Send>) {
    while let Ok(bytes) = inbox.recv() {
        if writer
            .write_all(&bytes)
            .and_then(|()| writer.flush())
            .is_err()
        {
            return;
        }
    }
}

struct Intake {
    epoch: EngineEpoch,
    backlog: SyncSender<Stamped<EngineEvent>>,
    last_frame_ms: Arc<AtomicU64>,
    dropped: Arc<AtomicU64>,
    clock: Clock,
}

impl Intake {
    fn mark_alive(&self) {
        self.last_frame_ms
            .store(self.clock.now_ms().max(1), Ordering::Release);
    }

    fn hold(&self, event: Stamped<EngineEvent>) -> bool {
        match self.backlog.try_send(event) {
            Ok(()) => true,
            Err(TrySendError::Full(_)) => {
                self.dropped.fetch_add(1, Ordering::AcqRel);
                true
            }
            Err(TrySendError::Disconnected(_)) => false,
        }
    }
}

fn read_loop(reader: Box<dyn io::Read + Send>, intake: Intake) {
    let epoch = intake.epoch;
    let mut frames = FrameReader::new(reader);
    loop {
        let (kind, payload) = match frames.next_frame() {
            Ok(Some(frame)) => frame,
            Ok(None) => return,
            Err(error) => {
                log::warn!(
                    "engine ipc: closing the reader for epoch {}: {error}",
                    epoch.get()
                );
                return;
            }
        };
        let stamped = match EngineMessage::decode(kind, &payload) {
            Ok(stamped) if stamped.epoch == epoch => stamped,
            Ok(stamped) => {
                log::warn!(
                    "engine ipc: engine epoch {} sent a frame claiming epoch {}",
                    epoch.get(),
                    stamped.epoch.get()
                );
                continue;
            }
            Err(error) => {
                log::warn!("engine ipc: dropping a malformed engine frame: {error}");
                continue;
            }
        };
        intake.mark_alive();
        if let Some(value) = stamped.value.into_event(epoch)
            && !intake.hold(Stamped { epoch, value })
        {
            return;
        }
    }
}

fn deliver_loop(
    pending: Receiver<Stamped<EngineEvent>>,
    events: SyncSender<Stamped<EngineEvent>>,
    cancelled: Arc<AtomicBool>,
) {
    while let Ok(mut next) = pending.recv() {
        loop {
            if cancelled.load(Ordering::Acquire) {
                return;
            }
            match events.try_send(next) {
                Ok(()) => break,
                Err(TrySendError::Disconnected(_)) => return,
                Err(TrySendError::Full(back)) => {
                    next = back;
                    thread::park_timeout(DELIVERY_RETRY);
                }
            }
        }
    }
}
