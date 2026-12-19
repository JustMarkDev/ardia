use std::sync::Mutex;

use ardia_engine::recent::Recent;

pub(crate) const KNOWN_DEVICES: usize = 128;
pub(crate) const ASKED_AT_ONCE: usize = 8;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Lookup {
    Known(bool),
    Ask,
    Waiting,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct DeviceKinds {
    known: Recent<u64, bool, KNOWN_DEVICES>,
    asked: Vec<u64>,
}

impl DeviceKinds {
    pub(crate) fn lookup(&mut self, sender: u64) -> Lookup {
        if let Some(&trackpad) = self.known.get(&sender) {
            return Lookup::Known(trackpad);
        }
        if self.asked.contains(&sender) || self.asked.len() >= ASKED_AT_ONCE {
            return Lookup::Waiting;
        }
        self.asked.push(sender);
        Lookup::Ask
    }

    pub(crate) fn answer(&mut self, sender: u64, trackpad: bool) {
        self.asked.retain(|&asked| asked != sender);
        self.known.insert(sender, trackpad);
    }

    #[cfg(test)]
    pub(crate) fn asked(&self) -> &[u64] {
        &self.asked
    }
}

pub(crate) fn trackpad_without_waiting(
    kinds: &Mutex<DeviceKinds>,
    sender: u64,
    ask: impl FnOnce(),
) -> bool {
    let lookup = kinds
        .lock()
        .map_or(Lookup::Waiting, |mut kinds| kinds.lookup(sender));
    match lookup {
        Lookup::Known(trackpad) => trackpad,
        Lookup::Ask => {
            ask();
            false
        }
        Lookup::Waiting => false,
    }
}

pub(crate) fn answer(kinds: &Mutex<DeviceKinds>, sender: u64, trackpad: bool) {
    if let Ok(mut kinds) = kinds.lock() {
        kinds.answer(sender, trackpad);
    }
}

#[cfg(test)]
mod tests;
