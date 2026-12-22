use super::top::Descending;
use super::{Candidate, incremental};
use crate::TabId;

#[derive(Clone, Copy, Eq, Ord, PartialEq, PartialOrd)]
pub(super) enum Source<'a> {
    Listed(Option<&'a incremental::Rank>, usize),
    Extra(usize),
}

#[derive(Clone, Copy)]
pub(super) struct Ranked<'c> {
    pub(super) c: &'c Candidate,
    pub(super) tab: Option<&'c TabId>,
    pub(super) m: f64,
    pub(super) s: f64,
    pub(super) place: f64,
    pub(super) order: Source<'c>,
}

impl<'c> Ranked<'c> {
    pub(super) fn page_key(&self) -> (Descending, Source<'c>) {
        (Descending(self.s), self.order)
    }

    pub(super) fn place_key(&self) -> (Descending, Descending, Source<'c>) {
        (Descending(self.place), Descending(self.s), self.order)
    }

    pub(super) fn tab_key(&self) -> (Descending, Descending, Source<'c>) {
        (Descending(self.m), Descending(self.s), self.order)
    }

    pub(super) fn or_better(self, held: Option<Self>) -> Self {
        held.filter(|held| held.page_key() <= self.page_key())
            .unwrap_or(self)
    }
}

#[derive(Clone, Copy)]
pub(super) struct Floors {
    pub(super) place: f64,
    pub(super) enter: f64,
}

impl Floors {
    pub(super) const NONE: Self = Self {
        place: f64::NEG_INFINITY,
        enter: f64::NEG_INFINITY,
    };
}
