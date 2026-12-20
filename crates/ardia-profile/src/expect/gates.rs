use serde_json::{Map, Value};

use super::kinds::held_bucket_ms;

pub const GATE_EVENT: &str = "app_gate_stuck";
pub const STUCK_AFTER_NS: u64 = 2_000_000_000;
pub const TRACKED: usize = 32;
const SESSION_CAP: u8 = 12;
const COOLDOWN_NS: u64 = 60_000_000_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Gate {
    OmniboxIndex,
    ContentRules,
    PageFirst,
    ProfileWaits,
    SwitchHold,
}

pub const GATES: usize = 5;

impl Gate {
    pub const ALL: [Gate; GATES] = [
        Gate::OmniboxIndex,
        Gate::ContentRules,
        Gate::PageFirst,
        Gate::ProfileWaits,
        Gate::SwitchHold,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Gate::OmniboxIndex => "omnibox_pending_index",
            Gate::ContentRules => "content_rules_when_ready",
            Gate::PageFirst => "page_first",
            Gate::ProfileWaits => "profile_waits",
            Gate::SwitchHold => "switch_hold",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Entry {
    slot: Option<u8>,
    serial: u32,
    period: u32,
}

#[derive(Clone, Copy, Debug)]
struct Waiter {
    serial: u32,
    at_ns: u64,
    period: u32,
}

#[derive(Clone, Copy)]
struct Queue {
    entries: [Option<Waiter>; TRACKED],
    untracked: u32,
    untracked_earlier: u32,
    reported_serial: Option<u32>,
    last_report_ns: Option<u64>,
}

impl Queue {
    const EMPTY: Queue = Queue {
        entries: [None; TRACKED],
        untracked: 0,
        untracked_earlier: 0,
        reported_serial: None,
        last_report_ns: None,
    };

    fn current(&self, period: u32) -> impl Iterator<Item = &Waiter> {
        self.entries
            .iter()
            .flatten()
            .filter(move |waiter| waiter.period == period)
    }

    fn depth(&self, period: u32) -> u32 {
        self.current(period).count() as u32 + self.untracked
    }

    fn oldest(&self, period: u32) -> Option<(u32, u64)> {
        self.current(period)
            .min_by_key(|waiter| waiter.at_ns)
            .map(|waiter| (waiter.serial, waiter.at_ns))
    }
}

pub struct Gates {
    queues: [Queue; GATES],
    serial: u32,
    period: u32,
    reported: u8,
}

impl Default for Gates {
    fn default() -> Self {
        Self::new()
    }
}

impl Gates {
    pub const fn new() -> Self {
        Self {
            queues: [Queue::EMPTY; GATES],
            serial: 0,
            period: 0,
            reported: 0,
        }
    }

    pub fn depth(&self, gate: Gate) -> u32 {
        self.queues[gate as usize].depth(self.period)
    }

    pub fn consent_changed(&mut self) {
        self.period = self.period.wrapping_add(1);
        self.reported = 0;
        for queue in &mut self.queues {
            queue.entries = [None; TRACKED];
            queue.untracked_earlier = queue.untracked_earlier.saturating_add(queue.untracked);
            queue.untracked = 0;
            queue.reported_serial = None;
            queue.last_report_ns = None;
        }
    }

    pub fn enter(&mut self, gate: Gate, now_ns: u64) -> Entry {
        self.serial = self.serial.wrapping_add(1);
        let entry = Entry {
            slot: None,
            serial: self.serial,
            period: self.period,
        };
        let queue = &mut self.queues[gate as usize];
        match queue.entries.iter().position(Option::is_none) {
            Some(slot) => {
                queue.entries[slot] = Some(Waiter {
                    serial: entry.serial,
                    at_ns: now_ns,
                    period: entry.period,
                });
                Entry {
                    slot: Some(slot as u8),
                    ..entry
                }
            }
            None => {
                queue.untracked = queue.untracked.saturating_add(1);
                entry
            }
        }
    }

    pub fn leave(&mut self, gate: Gate, entry: Entry) {
        let current = entry.period == self.period;
        let queue = &mut self.queues[gate as usize];
        match entry.slot {
            Some(slot) => {
                let held = &mut queue.entries[usize::from(slot)];
                if held.is_some_and(|waiter| waiter.serial == entry.serial) {
                    *held = None;
                }
            }
            None if current => queue.untracked = queue.untracked.saturating_sub(1),
            None => queue.untracked_earlier = queue.untracked_earlier.saturating_sub(1),
        }
    }

    pub fn next_due(&self) -> Option<u64> {
        self.queues
            .iter()
            .filter_map(|queue| {
                let (serial, at) = queue.oldest(self.period)?;
                (queue.reported_serial != Some(serial)).then(|| at.saturating_add(STUCK_AFTER_NS))
            })
            .min()
    }

    pub fn tick(&mut self, now_ns: u64, sharing: bool, mut found: impl FnMut(Map<String, Value>)) {
        let period = self.period;
        for gate in Gate::ALL {
            let queue = &mut self.queues[gate as usize];
            let Some((serial, at)) = queue.oldest(period) else {
                continue;
            };
            let held = now_ns.saturating_sub(at);
            if held < STUCK_AFTER_NS || queue.reported_serial == Some(serial) {
                continue;
            }
            queue.reported_serial = Some(serial);
            if !sharing
                || self.reported >= SESSION_CAP
                || queue
                    .last_report_ns
                    .is_some_and(|last| now_ns.saturating_sub(last) < COOLDOWN_NS)
            {
                continue;
            }
            queue.last_report_ns = Some(now_ns);
            self.reported += 1;
            found(Map::from_iter([
                ("gate".into(), gate.name().into()),
                ("oldest_ms".into(), held_bucket_ms(held).into()),
                ("depth".into(), queue.depth(period).into()),
            ]));
        }
    }
}
