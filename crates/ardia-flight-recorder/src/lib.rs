#![no_std]
#![forbid(unsafe_code)]
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use core::sync::atomic::{
    AtomicU64,
    Ordering::{AcqRel, Acquire, Relaxed, Release},
};

#[cfg(test)]
extern crate std;
#[cfg(any(kani, test))]
mod proofs;
#[cfg(test)]
mod tests;

pub const CAPACITY: usize = 2048;
pub const TAIL: usize = 256;
const WINDOW_NS: u64 = 5_000_000_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u16)]
pub enum ActionKind {
    Other,
    Open,
    Select,
    Close,
    Navigate,
    Update,
    SwitchProfile,
    CommandBar,
}

const MASK: u64 = CAPACITY as u64 - 1;
const WRITING: u64 = 1;
const EMPTY: u64 = 2;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(u8)]
pub enum EventKind {
    #[default]
    FrameStart,
    FrameEnd,
    Action,
    EngineIpcSend,
    EngineIpcRecv,
    SpanBegin,
    SpanEnd,
    MemoryPressure,
    FocusChange,
    WindowEvent,
}

const KINDS: [EventKind; 10] = [
    EventKind::FrameStart,
    EventKind::FrameEnd,
    EventKind::Action,
    EventKind::EngineIpcSend,
    EventKind::EngineIpcRecv,
    EventKind::SpanBegin,
    EventKind::SpanEnd,
    EventKind::MemoryPressure,
    EventKind::FocusChange,
    EventKind::WindowEvent,
];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FlightEvent {
    pub timestamp_ns: u64,
    pub kind: EventKind,
    pub arg0: u16,
    pub arg1: u16,
}

impl FlightEvent {
    fn payload(self) -> u64 {
        self.kind as u64 | (u64::from(self.arg0) << 8) | (u64::from(self.arg1) << 24)
    }

    fn decode(timestamp_ns: u64, payload: u64) -> Option<Self> {
        Some(Self {
            timestamp_ns,
            kind: *KINDS.get((payload & 255) as usize)?,
            arg0: (payload >> 8) as u16,
            arg1: (payload >> 24) as u16,
        })
    }
}

struct Slot {
    generation: AtomicU64,
    timestamp_ns: AtomicU64,
    payload: AtomicU64,
}

impl Slot {
    const fn new() -> Self {
        Self {
            generation: AtomicU64::new(EMPTY),
            timestamp_ns: AtomicU64::new(0),
            payload: AtomicU64::new(0),
        }
    }

    fn publish(&self, generation: u64, event: FlightEvent) -> bool {
        let old = self.generation.load(Relaxed);
        if old == WRITING || (old != EMPTY && !later(generation, old)) {
            return false;
        }
        if self
            .generation
            .compare_exchange(old, WRITING, AcqRel, Relaxed)
            .is_err()
        {
            return false;
        }
        self.timestamp_ns.store(event.timestamp_ns, Release);
        self.payload.store(event.payload(), Release);
        self.generation.store(generation, Release);
        true
    }

    fn read(
        &self,
        generation: u64,
        mut load: impl FnMut(&AtomicU64) -> u64,
    ) -> Option<FlightEvent> {
        if load(&self.generation) != generation {
            return None;
        }
        let timestamp_ns = load(&self.timestamp_ns);
        let payload = load(&self.payload);
        if load(&self.generation) != generation {
            return None;
        }
        FlightEvent::decode(timestamp_ns, payload)
    }
}

fn later(a: u64, b: u64) -> bool {
    (a.wrapping_sub(b) as i64) > 0
}

fn position(sequence: u64) -> (usize, u64) {
    ((sequence & MASK) as usize, sequence & !MASK)
}

pub struct FlightRecorder {
    next: AtomicU64,
    slots: [Slot; CAPACITY],
}

const _: () = assert!(CAPACITY.is_power_of_two() && CAPACITY > EMPTY as usize);
const _: () = assert!(size_of::<FlightRecorder>() <= 64 * 1024);

impl Default for FlightRecorder {
    fn default() -> Self {
        Self::new()
    }
}

impl FlightRecorder {
    #[expect(
        clippy::large_stack_arrays,
        reason = "const initialization of the static ring"
    )]
    pub const fn new() -> Self {
        Self {
            next: AtomicU64::new(0),
            slots: [const { Slot::new() }; CAPACITY],
        }
    }

    #[inline]
    pub fn record(&self, event: FlightEvent) -> bool {
        let (index, generation) = position(self.next.fetch_add(1, Relaxed));
        self.slots[index].publish(generation, event)
    }

    pub fn snapshot_into<'a>(&self, output: &'a mut [FlightEvent]) -> &'a [FlightEvent] {
        self.copy_tail(output, |_| true)
    }

    pub fn recent_before<'a>(
        &self,
        until_ns: u64,
        output: &'a mut [FlightEvent],
    ) -> &'a [FlightEvent] {
        self.copy_tail(output, |event| {
            until_ns.wrapping_sub(event.timestamp_ns) <= WINDOW_NS
        })
    }

    fn copy_tail<'a>(
        &self,
        output: &'a mut [FlightEvent],
        accept: impl Fn(&FlightEvent) -> bool,
    ) -> &'a [FlightEvent] {
        let end = self.next.load(Acquire);
        let mut count = 0;
        for age in 1..=CAPACITY {
            if count == output.len() {
                break;
            }
            let (index, generation) = position(end.wrapping_sub(age as u64));
            if let Some(event) = self.slots[index].read(generation, |word| word.load(Acquire))
                && accept(&event)
            {
                output[count] = event;
                count += 1;
            }
        }
        output[..count].reverse();
        &output[..count]
    }

    #[expect(
        clippy::large_stack_arrays,
        reason = "owned fixed capacity tail, use snapshot_into on limited stacks"
    )]
    pub fn snapshot_recent(&self, max_events: usize) -> Snapshot {
        let mut events = [FlightEvent::default(); CAPACITY];
        let len = self
            .snapshot_into(&mut events[..max_events.min(CAPACITY)])
            .len();
        Snapshot { events, len }
    }
}

pub struct Snapshot {
    events: [FlightEvent; CAPACITY],
    len: usize,
}

impl core::ops::Deref for Snapshot {
    type Target = [FlightEvent];

    fn deref(&self) -> &Self::Target {
        &self.events[..self.len]
    }
}
