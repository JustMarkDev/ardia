use serde_json::{Map, Value};

use super::kinds::Kind;

pub const FRUSTRATION_EVENT: &str = "app_frustration";
pub const QUIT_AFTER_STUCK_NS: u64 = 10_000_000_000;
pub const RELAUNCH_AFTER_QUIT_MS: u64 = 10_000;
pub const CLOSE_SOON_NS: u64 = 5_000_000_000;
const PENDING: usize = 16;
const PER_SIGNAL_CAP: u8 = 20;
const OPEN_WINDOWS: usize = 32;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Signal {
    DeadClickRepeat,
    EnterRepeat,
    QuitAfterStuck,
    RelaunchAfterQuit,
    DockWhileActive,
    CloseSoonAfterOpen,
}

pub const SIGNALS: usize = 6;

impl Signal {
    pub fn name(self) -> &'static str {
        match self {
            Signal::DeadClickRepeat => "dead_click_repeat",
            Signal::EnterRepeat => "enter_repeat",
            Signal::QuitAfterStuck => "quit_after_stuck",
            Signal::RelaunchAfterQuit => "relaunch_after_quit",
            Signal::DockWhileActive => "dock_while_active",
            Signal::CloseSoonAfterOpen => "close_soon_after_open",
        }
    }
}

pub struct Frustration {
    pending: [Option<(Signal, Option<Kind>)>; PENDING],
    sent: [u8; SIGNALS],
    dropped: u32,
    opened: [Option<(u64, u64)>; OPEN_WINDOWS],
}

impl Default for Frustration {
    fn default() -> Self {
        Self::new()
    }
}

impl Frustration {
    pub const fn new() -> Self {
        Self {
            pending: [None; PENDING],
            sent: [0; SIGNALS],
            dropped: 0,
            opened: [None; OPEN_WINDOWS],
        }
    }

    pub fn consent_changed(&mut self) {
        self.pending = [None; PENDING];
        self.opened = [None; OPEN_WINDOWS];
        self.sent = [0; SIGNALS];
    }

    pub fn has_pending(&self) -> bool {
        self.pending.iter().any(Option::is_some)
    }

    pub fn note(&mut self, signal: Signal, during: Option<Kind>) -> bool {
        if self.sent[signal as usize] >= PER_SIGNAL_CAP {
            return false;
        }
        let Some(slot) = self.pending.iter_mut().find(|slot| slot.is_none()) else {
            self.dropped = self.dropped.saturating_add(1);
            return false;
        };
        *slot = Some((signal, during));
        true
    }

    pub fn window_opened(&mut self, window: u64, now_ns: u64) {
        let slot = self
            .opened
            .iter()
            .position(|slot| slot.is_none_or(|(id, _)| id == window))
            .or_else(|| {
                self.opened
                    .iter()
                    .enumerate()
                    .min_by_key(|(_, slot)| slot.map_or(0, |(_, at)| at))
                    .map(|(index, _)| index)
            });
        if let Some(slot) = slot {
            self.opened[slot] = Some((window, now_ns));
        }
    }

    pub fn window_closed(&mut self, window: u64, now_ns: u64) -> bool {
        let Some(slot) = self
            .opened
            .iter_mut()
            .find(|slot| slot.is_some_and(|(id, _)| id == window))
        else {
            return false;
        };
        let opened_at = slot.take().map_or(0, |(_, at)| at);
        now_ns.saturating_sub(opened_at) < CLOSE_SOON_NS
    }

    pub fn drain(&mut self, sharing: bool, mut found: impl FnMut(Map<String, Value>)) {
        for slot in &mut self.pending {
            let Some((signal, during)) = slot.take() else {
                continue;
            };
            let sent = &mut self.sent[signal as usize];
            if !sharing || *sent >= PER_SIGNAL_CAP {
                continue;
            }
            *sent += 1;
            found(Map::from_iter([
                ("signal".into(), signal.name().into()),
                ("during".into(), during.map_or("none", Kind::name).into()),
            ]));
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Carried {
    pub epoch: String,
    pub signals: [Option<Signal>; 2],
}

pub fn exit_marker(quit_ms: u64, stuck_recently: bool, epoch: &str) -> Option<String> {
    let plain = !epoch.is_empty() && !epoch.contains(char::is_whitespace);
    plain.then(|| format!("{quit_ms} {} {epoch}", u8::from(stuck_recently)))
}

pub fn read_exit_marker(marker: &str, now_ms: u64) -> Option<Carried> {
    let mut parts = marker.split_ascii_whitespace();
    let quit_ms = parts.next()?.parse::<u64>().ok()?;
    let stuck = parts.next()? == "1";
    let epoch = parts.next()?.to_owned();
    let relaunched = now_ms >= quit_ms && now_ms - quit_ms < RELAUNCH_AFTER_QUIT_MS;
    Some(Carried {
        epoch,
        signals: [
            stuck.then_some(Signal::QuitAfterStuck),
            relaunched.then_some(Signal::RelaunchAfterQuit),
        ],
    })
}
