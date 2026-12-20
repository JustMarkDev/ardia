use std::time::Instant;

use ardia_flight_recorder::{ActionKind, EventKind, FlightEvent, FlightRecorder, TAIL};
use ardia_mobile_store::TabAction;

#[derive(Debug, Clone, Copy, uniffi::Record)]
pub struct FlightSample {
    pub timestamp_ns: u64,
    pub kind: u8,
    pub arg0: u16,
    pub arg1: u16,
}

pub(crate) struct Timeline {
    started: Instant,
    flight: Box<FlightRecorder>,
}

impl Timeline {
    pub(crate) fn new() -> Self {
        Self {
            started: Instant::now(),
            flight: Box::default(),
        }
    }

    fn elapsed_ns(&self) -> u64 {
        u64::try_from(self.started.elapsed().as_nanos()).unwrap_or(u64::MAX)
    }

    pub(crate) fn note(&self, kind: EventKind, arg0: u16) {
        self.flight.record(FlightEvent {
            timestamp_ns: self.elapsed_ns(),
            kind,
            arg0,
            arg1: 0,
        });
    }

    pub(crate) fn tab(&self, action: &TabAction) {
        let kind = match action {
            TabAction::Open { .. } => ActionKind::Open,
            TabAction::Select { .. } => ActionKind::Select,
            TabAction::Close { .. }
            | TabAction::CloseAll
            | TabAction::ClosePrivate { .. }
            | TabAction::CloseAllPrivate => ActionKind::Close,
            TabAction::Update { .. } => ActionKind::Update,
            _ => ActionKind::Other,
        };
        self.note(EventKind::Action, kind as u16);
    }

    pub(crate) fn recent(&self) -> Vec<FlightSample> {
        let mut buf = [FlightEvent::default(); TAIL];
        self.flight
            .recent_before(self.elapsed_ns(), &mut buf)
            .iter()
            .map(|event| FlightSample {
                timestamp_ns: event.timestamp_ns,
                kind: event.kind as u8,
                arg0: event.arg0,
                arg1: event.arg1,
            })
            .collect()
    }
}
