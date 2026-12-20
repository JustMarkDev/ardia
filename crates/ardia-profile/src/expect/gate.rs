pub use super::gates::{GATE_EVENT, Gate, STUCK_AFTER_NS};

use super::gates::Entry;
use super::{WATCHDOG, with_watchdog};
use crate::record::ENABLED;
use crate::trace::flight::{EventKind, note};

#[must_use = "a gate counts its waiter until the Held drops"]
#[derive(Debug)]
pub struct Held {
    gate: Gate,
    entry: Option<Entry>,
}

pub fn hold(gate: Gate) -> Held {
    let entry = ENABLED.then(|| with_watchdog(|watchdog, now| watchdog.gates.enter(gate, now)));
    note(EventKind::SpanBegin, gate as u16, 0);
    Held { gate, entry }
}

pub fn depth(gate: Gate) -> u32 {
    WATCHDOG.lock().gates.depth(gate)
}

impl Clone for Held {
    fn clone(&self) -> Self {
        match self.entry {
            Some(_) => hold(self.gate),
            None => Held {
                gate: self.gate,
                entry: None,
            },
        }
    }
}

impl PartialEq for Held {
    fn eq(&self, other: &Self) -> bool {
        self.gate == other.gate
    }
}

impl Eq for Held {}

impl Drop for Held {
    fn drop(&mut self) {
        if let Some(entry) = self.entry.take() {
            let gate = self.gate;
            note(EventKind::SpanEnd, gate as u16, 0);
            with_watchdog(|watchdog, _| watchdog.gates.leave(gate, entry));
        }
    }
}
