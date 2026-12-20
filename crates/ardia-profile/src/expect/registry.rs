use super::kinds::{Category, KINDS, Kind, Stage};

pub const SLOTS: usize = 16;
pub const SESSION_CAP: u8 = 12;
pub const COOLDOWN_NS: u64 = 60_000_000_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Surface {
    pub category: Category,
    pub window: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Token {
    slot: u8,
    serial: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum End {
    Fulfilled,
    Cancelled,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stuck {
    pub kind: Kind,
    pub stage: Stage,
    pub surface: Surface,
    pub held_ns: u64,
    pub reported: bool,
}

#[derive(Clone, Copy, Debug)]
struct Live {
    serial: u32,
    kind: Kind,
    stage: Stage,
    surface: Surface,
    started_ns: u64,
    deadline_ns: u64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Tally {
    pub started: u64,
    pub fulfilled: u64,
    pub stuck: u64,
    pub cancelled: u64,
    pub refused: u64,
}

impl Tally {
    #[cfg(any(test, kani))]
    pub fn ended(&self) -> u64 {
        self.fulfilled + self.stuck + self.cancelled
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Began {
    New(Token),
    Already(Token),
    Full,
}

impl Began {
    pub fn token(self) -> Option<Token> {
        match self {
            Began::New(token) | Began::Already(token) => Some(token),
            Began::Full => None,
        }
    }
}

#[derive(Clone)]
pub struct Registry {
    slots: [Option<Live>; SLOTS],
    serial: u32,
    reported: u8,
    last_report_ns: [Option<u64>; KINDS],
    last_stuck_ns: Option<u64>,
    tally: Tally,
}

impl Default for Registry {
    fn default() -> Self {
        Self::new()
    }
}

impl Registry {
    pub const fn new() -> Self {
        Self {
            slots: [None; SLOTS],
            serial: 0,
            reported: 0,
            last_report_ns: [None; KINDS],
            last_stuck_ns: None,
            tally: Tally {
                started: 0,
                fulfilled: 0,
                stuck: 0,
                cancelled: 0,
                refused: 0,
            },
        }
    }

    #[cfg(any(test, kani))]
    pub fn tally(&self) -> Tally {
        self.tally
    }

    #[cfg(any(test, kani))]
    pub fn live(&self) -> usize {
        self.slots.iter().flatten().count()
    }

    #[cfg(any(test, kani))]
    pub fn is_live(&self, token: Token) -> bool {
        self.slots
            .get(usize::from(token.slot))
            .is_some_and(|slot| slot.is_some_and(|live| live.serial == token.serial))
    }

    pub fn last_stuck_ns(&self) -> Option<u64> {
        self.last_stuck_ns
    }

    pub fn oldest_live_kind(&self) -> Option<Kind> {
        self.slots
            .iter()
            .flatten()
            .min_by_key(|live| live.started_ns)
            .map(|live| live.kind)
    }

    pub fn next_deadline(&self) -> Option<u64> {
        self.slots
            .iter()
            .flatten()
            .map(|live| live.deadline_ns)
            .min()
    }

    pub fn expect(&mut self, kind: Kind, surface: Surface, now_ns: u64) -> Began {
        if let Some((index, live)) = self.find(|live| live.kind == kind && live.surface == surface)
        {
            return Began::Already(Token {
                slot: index,
                serial: live.serial,
            });
        }
        let Some(index) = self.slots.iter().position(Option::is_none) else {
            self.tally.refused += 1;
            return Began::Full;
        };
        self.serial = self.serial.wrapping_add(1);
        self.slots[index] = Some(Live {
            serial: self.serial,
            kind,
            stage: Stage::Started,
            surface,
            started_ns: now_ns,
            deadline_ns: now_ns.saturating_add(kind.deadline_ns()),
        });
        self.tally.started += 1;
        Began::New(Token {
            slot: index as u8,
            serial: self.serial,
        })
    }

    pub fn advance(&mut self, token: Token, stage: Stage) -> bool {
        match self.live_mut(token) {
            Some(live) => {
                live.stage = stage;
                true
            }
            None => false,
        }
    }

    pub fn fulfil(&mut self, token: Token) -> bool {
        self.end(token, End::Fulfilled)
    }

    pub fn cancel(&mut self, token: Token) -> bool {
        self.end(token, End::Cancelled)
    }

    pub fn fulfil_where(&mut self, kind: Kind, matches: impl Fn(&Surface) -> bool) -> usize {
        self.end_where(End::Fulfilled, |live| {
            live.kind == kind && matches(&live.surface)
        })
    }

    pub fn cancel_where(&mut self, kind: Kind, matches: impl Fn(&Surface) -> bool) -> usize {
        self.end_where(End::Cancelled, |live| {
            live.kind == kind && matches(&live.surface)
        })
    }

    pub fn advance_where(
        &mut self,
        kind: Kind,
        stage: Stage,
        matches: impl Fn(&Surface) -> bool,
    ) -> usize {
        let mut advanced = 0;
        for live in self.slots.iter_mut().flatten() {
            if live.kind == kind && matches(&live.surface) {
                live.stage = stage;
                advanced += 1;
            }
        }
        advanced
    }

    pub fn window_closed(&mut self, window: u64) -> usize {
        self.end_where(End::Cancelled, |live| live.surface.window == window)
    }

    pub fn consent_changed(&mut self) -> usize {
        self.last_stuck_ns = None;
        self.reported = 0;
        self.last_report_ns = [None; KINDS];
        self.end_where(End::Cancelled, |_| true)
    }

    pub fn tick(&mut self, now_ns: u64, sharing: bool, mut found: impl FnMut(Stuck)) -> usize {
        let mut ended = 0;
        for index in 0..SLOTS {
            let Some(live) = self.slots[index] else {
                continue;
            };
            if now_ns < live.deadline_ns {
                continue;
            }
            self.slots[index] = None;
            self.tally.stuck += 1;
            self.last_stuck_ns = Some(now_ns);
            ended += 1;
            let reported = sharing && self.admit(live.kind, now_ns);
            found(Stuck {
                kind: live.kind,
                stage: live.stage,
                surface: live.surface,
                held_ns: now_ns.saturating_sub(live.started_ns),
                reported,
            });
        }
        ended
    }

    fn admit(&mut self, kind: Kind, now_ns: u64) -> bool {
        if self.reported >= SESSION_CAP {
            return false;
        }
        let last = &mut self.last_report_ns[kind as usize];
        if last.is_some_and(|at| now_ns.saturating_sub(at) < COOLDOWN_NS) {
            return false;
        }
        *last = Some(now_ns);
        self.reported += 1;
        true
    }

    fn find(&self, matches: impl Fn(&Live) -> bool) -> Option<(u8, Live)> {
        self.slots
            .iter()
            .enumerate()
            .find_map(|(index, live)| live.filter(|live| matches(live)).map(|l| (index as u8, l)))
    }

    fn live_mut(&mut self, token: Token) -> Option<&mut Live> {
        self.slots
            .get_mut(usize::from(token.slot))?
            .as_mut()
            .filter(|live| live.serial == token.serial)
    }

    fn end(&mut self, token: Token, end: End) -> bool {
        if self.live_mut(token).is_none() {
            return false;
        }
        self.slots[usize::from(token.slot)] = None;
        self.count(end);
        true
    }

    fn end_where(&mut self, end: End, matches: impl Fn(&Live) -> bool) -> usize {
        let mut ended = 0;
        for slot in &mut self.slots {
            if slot.is_some_and(|live| matches(&live)) {
                *slot = None;
                ended += 1;
            }
        }
        for _ in 0..ended {
            self.count(end);
        }
        ended
    }

    fn count(&mut self, end: End) {
        match end {
            End::Fulfilled => self.tally.fulfilled += 1,
            End::Cancelled => self.tally.cancelled += 1,
        }
    }
}
