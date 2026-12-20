use crate::state::BrowserState;
use crate::windows::WindowKind;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ForkRefusal {
    Private,
    Peek,
    NotABrowsingWindow,
    NoPage,
}

impl ForkRefusal {
    pub const fn reason(self) -> &'static str {
        match self {
            Self::Private => "it's private, and a private tab is never copied",
            Self::Peek => "it's a Peek, which closes on its own",
            Self::NotABrowsingWindow => "it isn't in a normal browser window or Little Ardia",
            Self::NoPage => "it has no page to copy",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ForkSource {
    pub window: WindowKind,
    pub private: bool,
    pub peek: bool,
    pub has_page: bool,
}

impl ForkSource {
    pub fn of(state: &BrowserState, tab: &str) -> Option<Self> {
        let t = state.tab(tab)?;
        let w = state.window(t.window_id.as_str())?;
        Some(Self {
            window: w.kind,
            private: w.profile_id.is_incognito() || t.is_incognito(),
            peek: t.live.peek,
            has_page: !t.url.is_empty(),
        })
    }

    pub const fn refusal(self) -> Option<ForkRefusal> {
        if self.private || matches!(self.window, WindowKind::Incognito) {
            return Some(ForkRefusal::Private);
        }
        if self.peek {
            return Some(ForkRefusal::Peek);
        }
        if !matches!(self.window, WindowKind::Main | WindowKind::LittleArdia) {
            return Some(ForkRefusal::NotABrowsingWindow);
        }
        if !self.has_page {
            return Some(ForkRefusal::NoPage);
        }
        None
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Fork<T, O> {
    pub copy: T,
    pub source: Option<T>,
    pub owner: O,
    pub tether: Option<u64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CloseVerdict {
    OwnClone,
    OtherOwner,
    NotAClone,
}

#[derive(Clone, Debug)]
pub struct ForkLedger<T, O> {
    forks: Vec<Fork<T, O>>,
}

impl<T, O> Default for ForkLedger<T, O> {
    fn default() -> Self {
        Self { forks: Vec::new() }
    }
}

impl<T: Clone + Eq, O: Eq> ForkLedger<T, O> {
    pub fn record(&mut self, copy: T, source: T, owner: O, tether: Option<u64>) -> bool {
        let known = self
            .forks
            .iter()
            .any(|f| f.copy == copy || f.source.as_ref() == Some(&copy));
        if copy == source || known {
            return false;
        }
        self.forks.push(Fork {
            copy,
            source: Some(source),
            owner,
            tether,
        });
        true
    }

    pub fn fork_of(&self, copy: &T) -> Option<&Fork<T, O>> {
        self.forks.iter().find(|f| &f.copy == copy)
    }

    pub fn is_clone(&self, tab: &T) -> bool {
        self.fork_of(tab).is_some()
    }

    pub fn verdict(&self, tab: &T, owner: &O) -> CloseVerdict {
        match self.fork_of(tab) {
            None => CloseVerdict::NotAClone,
            Some(f) if &f.owner == owner => CloseVerdict::OwnClone,
            Some(_) => CloseVerdict::OtherOwner,
        }
    }

    pub fn forget(&mut self, tab: &T) {
        self.forks.retain(|f| &f.copy != tab);
        for f in &mut self.forks {
            if f.source.as_ref() == Some(tab) {
                f.source = None;
            }
        }
    }

    pub fn retain_open(&mut self, open: impl Fn(&T) -> bool) {
        self.forks.retain(|f| open(&f.copy));
        for f in &mut self.forks {
            if f.source.as_ref().is_some_and(|s| !open(s)) {
                f.source = None;
            }
        }
    }

    pub fn tethered_to(&self, connection: u64) -> Vec<T> {
        self.forks
            .iter()
            .filter(|f| f.tether == Some(connection))
            .map(|f| f.copy.clone())
            .collect()
    }

    pub fn len(&self) -> usize {
        self.forks.len()
    }

    pub fn is_empty(&self) -> bool {
        self.forks.is_empty()
    }
}

#[cfg(test)]
mod tests;

#[cfg(kani)]
mod proofs;
