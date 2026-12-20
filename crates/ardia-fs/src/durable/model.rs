use super::plan::{Finished, Health, Ledger, Source, Step, choose};

pub const VERSIONS: usize = 8;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Inode {
    pub version: u8,
    pub copy: bool,
    pub synced: bool,
    pub torn: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Name {
    pub durable: Option<Inode>,
    pub visible: Option<Inode>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Disk {
    pub primary: Name,
    pub backup: Name,
    new_temp: Option<Inode>,
    backup_temp: Option<Inode>,
    pub last: Option<u8>,
    pub prev: Option<u8>,
}

pub trait Chance {
    fn pick(&mut self) -> bool;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Violation {
    LostNewest,
    LostPrevious,
}

impl Disk {
    pub fn write(&mut self, plan: &[Step], version: u8, steps: usize) {
        for step in plan.iter().take(steps) {
            self.apply(*step, version);
        }
        if steps >= plan.len() {
            self.prev = self.last;
            self.last = Some(version);
        }
    }

    fn apply(&mut self, step: Step, version: u8) {
        match step {
            Step::StageNew => {
                self.new_temp = Some(Inode {
                    version,
                    copy: false,
                    synced: false,
                    torn: false,
                });
            }
            Step::SyncNew => {
                if let Some(inode) = self.new_temp.as_mut() {
                    inode.synced = true;
                }
            }
            Step::StageBackup => {
                self.backup_temp = self
                    .primary
                    .visible
                    .filter(|inode| !inode.torn)
                    .map(|inode| Inode {
                        copy: true,
                        synced: true,
                        ..inode
                    });
            }
            Step::PublishBackup => {
                if let Some(inode) = self.backup_temp.take() {
                    self.backup.visible = Some(inode);
                }
            }
            Step::PublishNew => {
                if let Some(inode) = self.new_temp.take() {
                    self.primary.visible = Some(inode);
                }
            }
            Step::SyncFolder => {
                self.primary.durable = self.primary.visible;
                self.backup.durable = self.backup.visible;
            }
        }
    }

    pub fn crash(&mut self, chance: &mut impl Chance) {
        let mut fate = [None::<bool>; VERSIONS * 2];
        for name in [&mut self.primary, &mut self.backup] {
            if name.durable != name.visible && chance.pick() {
                name.visible = name.durable;
            }
            if let Some(inode) = name.visible.as_mut() {
                if !inode.synced {
                    let slot = &mut fate
                        [usize::from(inode.version) % VERSIONS * 2 + usize::from(inode.copy)];
                    let torn = match *slot {
                        Some(torn) => torn,
                        None => {
                            let torn = chance.pick();
                            *slot = Some(torn);
                            torn
                        }
                    };
                    inode.torn |= torn;
                }
                inode.synced = true;
            }
            name.durable = name.visible;
        }
        self.new_temp = None;
        self.backup_temp = None;
    }

    pub fn recover(&self, corrupt: Option<(u8, bool)>) -> Option<Inode> {
        let health = |name: &Name| match name.visible {
            None => Health::Missing,
            Some(inode) if inode.torn || corrupt == Some((inode.version, inode.copy)) => {
                Health::Invalid
            }
            Some(_) => Health::Valid,
        };
        match choose(health(&self.primary), health(&self.backup)) {
            Source::Primary => self.primary.visible,
            Source::Backup => self.backup.visible,
            Source::Nothing => None,
        }
    }

    pub fn check(&self, keeps_backup: bool) -> Result<(), Violation> {
        if let Some(last) = self.last {
            match self.recover(None) {
                Some(inode) if inode.version >= last && !inode.torn => {}
                _ => return Err(Violation::LostNewest),
            }
        }
        if keeps_backup && let (Some(prev), Some(primary)) = (self.prev, self.primary.visible) {
            match self.recover(Some((primary.version, primary.copy))) {
                Some(inode) if inode.version >= prev && !inode.torn => {}
                _ => return Err(Violation::LostPrevious),
            }
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Op {
    Submit,
    Take(usize),
    Finish(usize, bool),
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Saves {
    pub ledger: Ledger,
    pub held: [Option<u64>; 2],
    pub on_disk: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OrderViolation {
    OlderOverNewer,
    NewestNeverWritten,
}

impl Saves {
    pub fn step(&mut self, op: Op) -> Result<(), OrderViolation> {
        match op {
            Op::Submit => {
                self.ledger.submit();
            }
            Op::Take(worker) => {
                let held = &mut self.held[worker % 2];
                if held.is_none() {
                    *held = self.ledger.take();
                }
            }
            Op::Finish(worker, ok) => {
                if let Some(ticket) = self.held[worker % 2].take() {
                    if ok {
                        if ticket <= self.on_disk {
                            return Err(OrderViolation::OlderOverNewer);
                        }
                        self.on_disk = ticket;
                    }
                    if self.ledger.finish(ticket, ok) == Finished::Retry
                        && ticket != self.ledger.issued()
                    {
                        return Err(OrderViolation::OlderOverNewer);
                    }
                }
            }
        }
        Ok(())
    }

    pub fn check_settled(&self) -> Result<(), OrderViolation> {
        if self.ledger.settled()
            && self.held.iter().all(Option::is_none)
            && (self.on_disk != self.ledger.issued() || self.ledger.written() != self.on_disk)
        {
            return Err(OrderViolation::NewestNeverWritten);
        }
        Ok(())
    }
}
