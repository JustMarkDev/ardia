use std::collections::HashMap;
use std::collections::hash_map::RandomState;
use std::hash::{BuildHasher, Hash};

pub trait Footprint {
    type Resource: Eq + Hash + Clone;

    fn class_of(resource: &Self::Resource) -> usize;
    fn classes() -> usize;
    fn effect(&self) -> Effect<Self::Resource>;
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Effect<R> {
    pub overwrites: Option<R>,
    pub droppable: bool,
    pub reads: Option<R>,
    pub reads_classes: &'static [usize],
    pub everything: bool,
}

impl<R> Effect<R> {
    pub fn upsert(resource: R) -> Self {
        Effect {
            overwrites: Some(resource),
            droppable: true,
            reads: None,
            reads_classes: &[],
            everything: false,
        }
    }

    pub fn remove(resource: R, reads_classes: &'static [usize]) -> Self {
        Effect {
            overwrites: Some(resource),
            droppable: false,
            reads: None,
            reads_classes,
            everything: false,
        }
    }

    pub fn edit(reads: Option<R>, reads_classes: &'static [usize]) -> Self {
        Effect {
            overwrites: None,
            droppable: false,
            reads,
            reads_classes,
            everything: false,
        }
    }

    pub fn everything() -> Self {
        Effect {
            overwrites: None,
            droppable: false,
            reads: None,
            reads_classes: &[],
            everything: true,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Sequenced<D> {
    pub seq: u64,
    pub origin: u64,
    pub delta: D,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Full {
    pub pending: usize,
}

const COMPACT_FLOOR: usize = 16;

#[derive(Clone, Copy)]
struct Droppable {
    index: usize,
    epoch: u64,
}

pub struct Mailbox<D: Footprint, S = RandomState> {
    pending: Vec<Option<Sequenced<D>>>,
    live: usize,
    droppable: HashMap<D::Resource, Droppable, S>,
    epochs: Vec<u64>,
    last_seq: u64,
    capacity: usize,
    starved: bool,
    in_flight: usize,
    checkpoint_after_drain: bool,
}

impl<D: Footprint> Mailbox<D, RandomState> {
    pub fn new(after_seq: u64, capacity: usize) -> Self {
        Mailbox::with_hasher(after_seq, capacity, RandomState::new())
    }
}

impl<D: Footprint, S: BuildHasher> Mailbox<D, S> {
    pub fn with_hasher(after_seq: u64, capacity: usize, hasher: S) -> Self {
        Mailbox {
            pending: Vec::new(),
            live: 0,
            droppable: HashMap::with_hasher(hasher),
            epochs: vec![0; D::classes()],
            last_seq: after_seq,
            capacity: capacity.max(1),
            starved: false,
            in_flight: 0,
            checkpoint_after_drain: false,
        }
    }

    pub fn last_seq(&self) -> u64 {
        self.last_seq
    }

    pub fn len(&self) -> usize {
        self.live
    }

    pub fn is_empty(&self) -> bool {
        self.live == 0
    }

    pub fn starved(&self) -> bool {
        self.starved
    }

    pub fn slots(&self) -> usize {
        self.pending.len()
    }

    pub fn in_flight(&self) -> usize {
        self.in_flight
    }

    pub fn held(&self) -> usize {
        self.live + self.in_flight
    }

    pub fn push(&mut self, delta: D) -> Result<u64, Full> {
        let effect = delta.effect();
        if effect.everything {
            self.clear_all();
            self.starved = false;
            self.checkpoint_after_drain = self.in_flight > 0;
            return Ok(self.append(delta, None, false, None));
        }
        let superseded = effect
            .overwrites
            .as_ref()
            .and_then(|resource| self.take_droppable(resource));
        if superseded.is_none() && self.held() >= self.capacity {
            self.starved = true;
            return Err(Full {
                pending: self.held(),
            });
        }
        if let Some(resource) = &effect.reads {
            self.droppable.remove(resource);
        }
        for class in effect.reads_classes {
            if let Some(epoch) = self.epochs.get_mut(*class) {
                *epoch += 1;
            }
        }
        let mark = if effect.droppable {
            effect.overwrites
        } else {
            None
        };
        Ok(self.append(delta, superseded, effect.droppable, mark))
    }

    pub fn drain(&mut self) -> Vec<Sequenced<D>> {
        let batch: Vec<Sequenced<D>> = self.pending.drain(..).flatten().collect();
        self.live = 0;
        self.in_flight = batch.len();
        self.checkpoint_after_drain = false;
        self.droppable.clear();
        self.bump_all();
        batch
    }

    pub fn settle(&mut self) {
        self.in_flight = 0;
        self.checkpoint_after_drain = false;
    }

    pub fn restore(&mut self, mut batch: Vec<Sequenced<D>>) {
        if self.checkpoint_after_drain {
            batch.clear();
        }
        self.settle();
        batch.extend(self.pending.drain(..).flatten());
        self.live = batch.len();
        self.pending = batch.into_iter().map(Some).collect();
        self.droppable.clear();
        self.bump_all();
    }

    fn take_droppable(&mut self, resource: &D::Resource) -> Option<u64> {
        let found = self.droppable.remove(resource)?;
        let current = self.epochs.get(D::class_of(resource)).copied();
        if current != Some(found.epoch) {
            return None;
        }
        let entry = self.pending.get_mut(found.index)?.take()?;
        self.live -= 1;
        Some(entry.origin)
    }

    fn append(
        &mut self,
        delta: D,
        inherited: Option<u64>,
        droppable: bool,
        mark: Option<D::Resource>,
    ) -> u64 {
        self.compact_if_sparse();
        self.last_seq += 1;
        let seq = self.last_seq;
        let index = self.pending.len();
        self.pending.push(Some(Sequenced {
            seq,
            origin: inherited.unwrap_or(seq),
            delta,
        }));
        self.live += 1;
        if let (true, Some(resource)) = (droppable, mark) {
            let epoch = self
                .epochs
                .get(D::class_of(&resource))
                .copied()
                .unwrap_or(0);
            self.droppable.insert(resource, Droppable { index, epoch });
        }
        seq
    }

    fn compact_if_sparse(&mut self) {
        let vacated = self.pending.len() - self.live;
        if vacated <= self.live.max(self.capacity.min(COMPACT_FLOOR)) {
            return;
        }
        let mut moved_to = Vec::with_capacity(self.pending.len());
        let mut next = 0usize;
        for entry in &self.pending {
            moved_to.push(next);
            if entry.is_some() {
                next += 1;
            }
        }
        let pending = &self.pending;
        self.droppable.retain(|_, slot| {
            let live = pending.get(slot.index).is_some_and(Option::is_some);
            if let (true, Some(to)) = (live, moved_to.get(slot.index)) {
                slot.index = *to;
            }
            live
        });
        self.pending.retain(Option::is_some);
    }

    fn clear_all(&mut self) {
        self.pending.clear();
        self.live = 0;
        self.droppable.clear();
        self.bump_all();
    }

    fn bump_all(&mut self) {
        for epoch in &mut self.epochs {
            *epoch += 1;
        }
    }
}

pub fn fresh(seq: u64, applied: u64) -> bool {
    seq > applied
}
