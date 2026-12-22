#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    StageNew,
    SyncNew,
    StageBackup,
    PublishBackup,
    PublishNew,
    SyncFolder,
}

pub const PLAIN: &[Step] = &[
    Step::StageNew,
    Step::SyncNew,
    Step::PublishNew,
    Step::SyncFolder,
];

pub const KEEPING_BACKUP: &[Step] = &[
    Step::StageNew,
    Step::SyncNew,
    Step::StageBackup,
    Step::PublishBackup,
    Step::PublishNew,
    Step::SyncFolder,
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Health {
    Missing,
    Invalid,
    Valid,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    Primary,
    Backup,
    Nothing,
}

pub fn choose(primary: Health, backup: Health) -> Source {
    match (primary, backup) {
        (Health::Valid, _) => Source::Primary,
        (Health::Invalid, Health::Valid) => Source::Backup,
        _ => Source::Nothing,
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Ledger {
    issued: u64,
    pending: Option<u64>,
    in_flight: Option<u64>,
    written: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Finished {
    Written,
    Superseded,
    Retry,
}

impl Ledger {
    pub fn submit(&mut self) -> u64 {
        self.issued += 1;
        self.pending = Some(self.issued);
        self.issued
    }

    pub fn take(&mut self) -> Option<u64> {
        if self.in_flight.is_some() {
            return None;
        }
        let ticket = self.pending.take()?;
        self.in_flight = Some(ticket);
        Some(ticket)
    }

    pub fn finish(&mut self, ticket: u64, ok: bool) -> Finished {
        if self.in_flight != Some(ticket) {
            return Finished::Superseded;
        }
        self.in_flight = None;
        if ok {
            self.written = self.written.max(ticket);
            Finished::Written
        } else if self.pending.is_none() {
            self.pending = Some(ticket);
            Finished::Retry
        } else {
            Finished::Superseded
        }
    }

    pub fn writing(&self) -> bool {
        self.in_flight.is_some()
    }

    pub fn settled(&self) -> bool {
        self.pending.is_none() && self.in_flight.is_none()
    }

    pub fn issued(&self) -> u64 {
        self.issued
    }

    pub fn written(&self) -> u64 {
        self.written
    }
}
