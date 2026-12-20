use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, SyncSender, TryRecvError, TrySendError, sync_channel};
use std::thread::Thread;

use crate::epoch::{EngineEpoch, EpochFence, FenceVerdict, Stamped};
use crate::message::{Command, EngineEvent};
use crate::surface::{SurfaceFrame, SurfaceSlot};

pub const LIFECYCLE_CAPACITY: usize = 64;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct CommandSeq(pub u64);

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BackpressureError {
    Full(Command),
    Disconnected(Command),
    TooLarge(Command),
}

impl std::fmt::Display for BackpressureError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            BackpressureError::Full(_) => write!(f, "the engine command queue is full"),
            BackpressureError::Disconnected(_) => write!(f, "the engine host has stopped"),
            BackpressureError::TooLarge(_) => write!(
                f,
                "the command does not fit in one {} byte engine frame",
                crate::frame::MAX_PAYLOAD_LEN
            ),
        }
    }
}

impl std::error::Error for BackpressureError {}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PollSummary {
    pub delivered: usize,
    pub dropped_stale: usize,
    pub surface_updated: bool,
    pub epoch_advanced: bool,
    pub host_gone: bool,
}

#[derive(Debug)]
pub(crate) struct OutboundCommand {
    pub(crate) seq: CommandSeq,
    pub(crate) command: Command,
}

pub(crate) struct HostSide {
    pub(crate) commands: Receiver<OutboundCommand>,
    pub(crate) events: SyncSender<Stamped<EngineEvent>>,
    pub(crate) lifecycle: SyncSender<Stamped<EngineEvent>>,
    pub(crate) published_epoch: Arc<AtomicU64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct ClosingTab {
    tab: u64,
    seq: CommandSeq,
    epoch: EngineEpoch,
}

pub struct EngineClient {
    commands: SyncSender<OutboundCommand>,
    events: Receiver<Stamped<EngineEvent>>,
    lifecycle: Receiver<Stamped<EngineEvent>>,
    published_epoch: Arc<AtomicU64>,
    fence: EpochFence,
    surface: SurfaceSlot,
    closing: Vec<ClosingTab>,
    announced: EngineEpoch,
    held: Option<Stamped<EngineEvent>>,
    next_seq: u64,
    dropped_stale_total: u64,
    host_thread: Option<Thread>,
}

pub(crate) fn connect(command_capacity: usize, event_capacity: usize) -> (EngineClient, HostSide) {
    let (command_tx, command_rx) = sync_channel(command_capacity);
    let (event_tx, event_rx) = sync_channel(event_capacity);
    let (lifecycle_tx, lifecycle_rx) = sync_channel(LIFECYCLE_CAPACITY);
    let published_epoch = Arc::new(AtomicU64::new(EngineEpoch::NONE.get()));
    let client = EngineClient {
        commands: command_tx,
        events: event_rx,
        lifecycle: lifecycle_rx,
        published_epoch: Arc::clone(&published_epoch),
        fence: EpochFence::default(),
        surface: SurfaceSlot::default(),
        closing: Vec::new(),
        announced: EngineEpoch::NONE,
        held: None,
        next_seq: 1,
        dropped_stale_total: 0,
        host_thread: None,
    };
    (
        client,
        HostSide {
            commands: command_rx,
            events: event_tx,
            lifecycle: lifecycle_tx,
            published_epoch,
        },
    )
}

impl EngineClient {
    pub(crate) fn wake_with(&mut self, host_thread: Thread) {
        self.host_thread = Some(host_thread);
    }

    pub fn submit_command(&mut self, command: Command) -> Result<CommandSeq, BackpressureError> {
        if !command.fits_in_a_frame() {
            return Err(BackpressureError::TooLarge(command));
        }
        let seq = CommandSeq(self.next_seq);
        let closing = match command {
            Command::Close { tab } => Some(tab),
            Command::Navigate { .. } | Command::Resize { .. } => None,
        };
        match self.commands.try_send(OutboundCommand { seq, command }) {
            Ok(()) => {
                if let Some(tab) = closing {
                    self.surface.forget(tab);
                    let epoch = EngineEpoch(self.published_epoch.load(Ordering::Acquire))
                        .max(self.fence.current());
                    self.closing.push(ClosingTab { tab, seq, epoch });
                }
                self.next_seq = self.next_seq.wrapping_add(1).max(1);
                if let Some(host_thread) = &self.host_thread {
                    host_thread.unpark();
                }
                Ok(seq)
            }
            Err(TrySendError::Full(outbound)) => Err(BackpressureError::Full(outbound.command)),
            Err(TrySendError::Disconnected(outbound)) => {
                Err(BackpressureError::Disconnected(outbound.command))
            }
        }
    }

    pub fn poll_events(
        &mut self,
        out: &mut Vec<Stamped<EngineEvent>>,
        budget: usize,
    ) -> PollSummary {
        let mut summary = PollSummary {
            epoch_advanced: self
                .fence
                .observe(EngineEpoch(self.published_epoch.load(Ordering::Acquire))),
            ..PollSummary::default()
        };
        self.drain_lifecycle(out, &mut summary, budget);
        while summary.delivered + summary.dropped_stale < budget {
            let next = match self.held.take() {
                Some(held) => held,
                None => match self.events.try_recv() {
                    Ok(stamped) => stamped,
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => {
                        summary.host_gone = true;
                        break;
                    }
                },
            };
            if self.awaits_its_start(next.epoch) {
                self.drain_lifecycle(out, &mut summary, budget);
                if self.awaits_its_start(next.epoch) {
                    self.held = Some(next);
                    break;
                }
            }
            self.accept(next, out, &mut summary);
        }
        let current = self.fence.current();
        self.closing.retain(|closing| closing.epoch >= current);
        self.dropped_stale_total = self
            .dropped_stale_total
            .saturating_add(summary.dropped_stale as u64);
        summary
    }

    fn drain_lifecycle(
        &mut self,
        out: &mut Vec<Stamped<EngineEvent>>,
        summary: &mut PollSummary,
        budget: usize,
    ) {
        while summary.delivered + summary.dropped_stale < budget {
            match self.lifecycle.try_recv() {
                Ok(stamped) => self.accept(stamped, out, summary),
                Err(TryRecvError::Empty | TryRecvError::Disconnected) => break,
            }
        }
    }

    fn awaits_its_start(&self, epoch: EngineEpoch) -> bool {
        epoch > self.announced && epoch >= self.fence.current()
    }

    fn accept(
        &mut self,
        stamped: Stamped<EngineEvent>,
        out: &mut Vec<Stamped<EngineEvent>>,
        summary: &mut PollSummary,
    ) {
        if let EngineEvent::Surface(frame) = stamped.value {
            let before = self.fence.current();
            let closed = self
                .closing
                .iter()
                .any(|closing| closing.tab == frame.tab && closing.epoch == frame.epoch);
            if !closed && self.surface.offer(&mut self.fence, frame) {
                summary.surface_updated = true;
                summary.epoch_advanced |= self.fence.current() != before;
                summary.delivered += 1;
            } else {
                summary.dropped_stale += 1;
            }
            return;
        }
        let verdict = self.fence.admit(stamped.epoch);
        if verdict.admitted() {
            summary.epoch_advanced |= !matches!(verdict, FenceVerdict::Current);
            if let EngineEvent::Started { .. } = stamped.value {
                self.announced = self.announced.max(stamped.epoch);
            }
            if let EngineEvent::CommandAck { seq } = stamped.value {
                self.closing.retain(|closing| {
                    closing.seq != CommandSeq(seq) || closing.epoch != stamped.epoch
                });
            }
            out.push(stamped);
            summary.delivered += 1;
        } else {
            summary.dropped_stale += 1;
        }
    }

    pub fn latest_surface_frame(&self, tab: u64) -> Option<SurfaceFrame> {
        self.surface.latest(&self.fence, tab)
    }

    pub fn current_epoch(&self) -> EngineEpoch {
        self.fence.current()
    }

    pub fn dropped_stale_total(&self) -> u64 {
        self.dropped_stale_total
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use super::*;
    use crate::surface::SurfaceHandle;

    fn navigate(tab: u64) -> Command {
        Command::Navigate {
            tab,
            url: "https://ardia.dev/".into(),
        }
    }

    fn announce(host: &HostSide, epoch: u64) {
        assert!(
            host.lifecycle
                .try_send(Stamped {
                    epoch: EngineEpoch(epoch),
                    value: EngineEvent::Started { replacing: None },
                })
                .is_ok()
        );
    }

    #[test]
    fn an_engine_event_never_overtakes_its_started_notice() {
        let (mut client, host) = connect(1, 16);
        host.published_epoch.store(1, Ordering::Release);
        assert!(
            host.events
                .try_send(Stamped {
                    epoch: EngineEpoch(1),
                    value: EngineEvent::Ready,
                })
                .is_ok()
        );
        let mut out = Vec::new();
        let summary = client.poll_events(&mut out, 16);
        assert!(
            out.is_empty(),
            "Ready reached the UI before Started: {out:?}"
        );
        assert_eq!(summary.delivered, 0);

        announce(&host, 1);
        client.poll_events(&mut out, 16);
        let values: Vec<_> = out.iter().map(|event| event.value.clone()).collect();
        assert_eq!(
            values,
            vec![EngineEvent::Started { replacing: None }, EngineEvent::Ready]
        );

        out.clear();
        assert!(
            host.events
                .try_send(Stamped {
                    epoch: EngineEpoch(2),
                    value: EngineEvent::Ready,
                })
                .is_ok()
        );
        host.published_epoch.store(3, Ordering::Release);
        announce(&host, 3);
        let summary = client.poll_events(&mut out, 16);
        assert_eq!(
            (summary.delivered, summary.dropped_stale),
            (1, 1),
            "an event whose Started never came is dropped once a newer engine is announced"
        );
    }

    #[test]
    fn a_full_queue_refuses_at_once_instead_of_waiting_for_the_engine() {
        let (mut client, host) = connect(2, 4);
        assert_eq!(client.submit_command(navigate(1)), Ok(CommandSeq(1)));
        assert_eq!(client.submit_command(navigate(2)), Ok(CommandSeq(2)));
        let started = Instant::now();
        let (done_tx, done_rx) = sync_channel(1);
        std::thread::spawn(move || {
            let refused = client.submit_command(navigate(3));
            let _ = done_tx.try_send((client, refused));
        });
        let mut finished = done_rx.try_recv();
        while matches!(finished, Err(TryRecvError::Empty))
            && started.elapsed() < Duration::from_secs(2)
        {
            std::thread::yield_now();
            finished = done_rx.try_recv();
        }
        assert!(
            started.elapsed() < Duration::from_millis(50),
            "submit_command waited on a full queue"
        );
        let Ok((mut client, refused)) = finished else {
            unreachable!("submit_command never returned on a full queue")
        };
        assert_eq!(refused, Err(BackpressureError::Full(navigate(3))));
        assert!(host.commands.try_recv().is_ok());
        assert_eq!(client.submit_command(navigate(3)), Ok(CommandSeq(3)));
        drop(host);
        assert_eq!(
            client.submit_command(navigate(4)),
            Err(BackpressureError::Disconnected(navigate(4)))
        );
    }

    #[test]
    fn events_from_an_engine_the_host_already_replaced_are_dropped() {
        let (mut client, host) = connect(1, 16);
        let send = |epoch: u64, value: EngineEvent| {
            host.events
                .try_send(Stamped {
                    epoch: EngineEpoch(epoch),
                    value,
                })
                .is_ok()
        };
        host.published_epoch.store(1, Ordering::Release);
        announce(&host, 1);
        assert!(send(1, EngineEvent::Ready));
        assert!(send(1, EngineEvent::CommandAck { seq: 1 }));
        let mut out = Vec::new();
        let summary = client.poll_events(&mut out, 16);
        assert_eq!(
            (
                summary.delivered,
                summary.dropped_stale,
                summary.epoch_advanced
            ),
            (3, 0, true)
        );

        host.published_epoch.store(2, Ordering::Release);
        assert!(send(1, EngineEvent::CommandAck { seq: 2 }));
        assert!(
            host.lifecycle
                .try_send(Stamped {
                    epoch: EngineEpoch(2),
                    value: EngineEvent::Started {
                        replacing: Some(crate::message::LossReason::Hung)
                    },
                })
                .is_ok()
        );
        assert!(send(
            1,
            EngineEvent::NavigationCommitted {
                tab: 1,
                url: "https://stale.example/".into()
            }
        ));
        assert!(send(2, EngineEvent::Ready));
        out.clear();
        let summary = client.poll_events(&mut out, 16);
        assert_eq!((summary.delivered, summary.dropped_stale), (2, 2));
        assert!(out.iter().all(|event| event.epoch == EngineEpoch(2)));
        assert_eq!(client.dropped_stale_total(), 2);
    }

    #[test]
    fn a_surface_from_a_replaced_engine_is_never_shown() {
        let (mut client, host) = connect(1, 16);
        let surface = |epoch: u64, frame_seq: u64| SurfaceFrame {
            epoch: EngineEpoch(epoch),
            tab: 1,
            frame_seq,
            handle: SurfaceHandle::MacOsCaContext {
                context_id: epoch as u32,
                width: 10,
                height: 10,
                scale_bits: 1.0f32.to_bits(),
            },
        };
        announce(&host, 1);
        assert!(
            host.events
                .try_send(Stamped {
                    epoch: EngineEpoch(1),
                    value: EngineEvent::Surface(surface(1, 1))
                })
                .is_ok()
        );
        let mut out = Vec::new();
        assert!(client.poll_events(&mut out, 16).surface_updated);
        out.clear();
        assert_eq!(client.latest_surface_frame(1), Some(surface(1, 1)));
        host.published_epoch.store(2, Ordering::Release);
        assert!(
            host.events
                .try_send(Stamped {
                    epoch: EngineEpoch(1),
                    value: EngineEvent::Surface(surface(1, 2))
                })
                .is_ok()
        );
        let summary = client.poll_events(&mut out, 16);
        assert!(!summary.surface_updated);
        assert_eq!(client.latest_surface_frame(1), None);
        assert!(out.is_empty());
    }

    #[test]
    fn a_surface_queued_before_a_tab_closed_never_brings_it_back() {
        let (mut client, host) = connect(4, 16);
        host.published_epoch.store(1, Ordering::Release);
        announce(&host, 1);
        let surface = |frame_seq: u64| SurfaceFrame {
            epoch: EngineEpoch(1),
            tab: 7,
            frame_seq,
            handle: SurfaceHandle::MacOsCaContext {
                context_id: 7,
                width: 10,
                height: 10,
                scale_bits: 1.0f32.to_bits(),
            },
        };
        let send = |value: EngineEvent| {
            host.events
                .try_send(Stamped {
                    epoch: EngineEpoch(1),
                    value,
                })
                .is_ok()
        };
        assert!(send(EngineEvent::Surface(surface(1))));
        let mut out = Vec::new();
        client.poll_events(&mut out, 16);
        assert_eq!(client.latest_surface_frame(7), Some(surface(1)));

        let close = client.submit_command(Command::Close { tab: 7 });
        assert!(close.is_ok());
        assert_eq!(client.latest_surface_frame(7), None);
        assert!(send(EngineEvent::Surface(surface(2))));
        client.poll_events(&mut out, 16);
        assert_eq!(
            client.latest_surface_frame(7),
            None,
            "a surface the engine sent before the close re-opened the tab"
        );

        let Ok(CommandSeq(seq)) = close else {
            unreachable!("checked above")
        };
        assert!(send(EngineEvent::CommandAck { seq }));
        assert!(send(EngineEvent::Surface(surface(3))));
        client.poll_events(&mut out, 16);
        assert_eq!(client.latest_surface_frame(7), Some(surface(3)));
    }

    #[test]
    fn a_command_too_large_for_a_frame_is_refused_up_front() {
        let (mut client, host) = connect(4, 4);
        let huge = Command::Navigate {
            tab: 1,
            url: "a".repeat(crate::frame::MAX_PAYLOAD_LEN),
        };
        assert_eq!(
            client.submit_command(huge.clone()),
            Err(BackpressureError::TooLarge(huge))
        );
        assert!(host.commands.try_recv().is_err());
        assert_eq!(client.submit_command(navigate(1)), Ok(CommandSeq(1)));
    }

    #[test]
    fn polling_stops_at_its_budget() {
        let (mut client, host) = connect(1, 16);
        announce(&host, 1);
        for seq in 0..10 {
            assert!(
                host.events
                    .try_send(Stamped {
                        epoch: EngineEpoch(1),
                        value: EngineEvent::CommandAck { seq }
                    })
                    .is_ok()
            );
        }
        let mut out = Vec::new();
        assert_eq!(client.poll_events(&mut out, 4).delivered, 4);
        assert_eq!(client.poll_events(&mut out, 100).delivered, 7);
    }
}
