use std::collections::{HashMap, HashSet};

use crate::history::{Transition, Visit};

const SPARE_ENTRIES: usize = 32;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NavigationCommit {
    pub tab_id: String,
    pub navigation_id: u64,
    pub url: String,
    pub title: String,
    pub favicon_url: Option<String>,
    pub transition: Transition,
    pub can_go_back: bool,
    pub can_go_forward: bool,
    pub committed_ms: i64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TabNavigation {
    pub can_go_back: bool,
    pub can_go_forward: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NavigationOutcome {
    pub revision: u64,
    pub tab_changed: bool,
    pub visit_id: Option<i64>,
    pub navigation: TabNavigation,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Committed {
    pub navigation_id: u64,
    pub url: String,
    pub title: String,
    pub visit: Option<Visit>,
    pub navigation: TabNavigation,
}

impl Committed {
    pub(crate) fn visit_id(&self) -> Option<i64> {
        self.visit.as_ref().map(|v| v.id)
    }
}

pub(crate) enum VisitStep {
    Record,
    Amend {
        visit: Visit,
        url: bool,
        title: bool,
    },
    Nothing,
}

#[derive(Default)]
pub(crate) struct Commits {
    by_tab: HashMap<String, Committed>,
    prune_at: usize,
}

impl Commits {
    pub(crate) fn get(&self, tab_id: &str) -> Option<&Committed> {
        self.by_tab.get(tab_id)
    }

    pub(crate) fn step(&self, commit: &NavigationCommit, keeps_history: bool) -> VisitStep {
        if !keeps_history {
            return VisitStep::Nothing;
        }
        match self.by_tab.get(&commit.tab_id) {
            Some(last) if last.navigation_id == commit.navigation_id => {
                let url = last.url != commit.url;
                let title = !commit.title.is_empty() && last.title != commit.title;
                match &last.visit {
                    Some(visit) if url || title => VisitStep::Amend {
                        visit: visit.clone(),
                        url,
                        title,
                    },
                    _ => VisitStep::Nothing,
                }
            }
            Some(last) if last.url == commit.url => VisitStep::Nothing,
            _ if commit.transition == Transition::Restored => VisitStep::Nothing,
            _ => VisitStep::Record,
        }
    }

    pub(crate) fn remember(&mut self, commit: &NavigationCommit, visit: Option<Visit>) -> bool {
        let last = self.by_tab.get(&commit.tab_id);
        let same_page = last.is_some_and(|last| {
            last.navigation_id == commit.navigation_id || last.url == commit.url
        });
        let kept_visit = visit.or_else(|| last.filter(|_| same_page).and_then(|l| l.visit.clone()));
        let title = if commit.title.is_empty() && same_page {
            last.map_or_else(String::new, |l| l.title.clone())
        } else {
            commit.title.clone()
        };
        self.by_tab.insert(
            commit.tab_id.clone(),
            Committed {
                navigation_id: commit.navigation_id,
                url: commit.url.clone(),
                title,
                visit: kept_visit,
                navigation: TabNavigation {
                    can_go_back: commit.can_go_back,
                    can_go_forward: commit.can_go_forward,
                },
            },
        );
        self.by_tab.len() > self.prune_at.max(SPARE_ENTRIES)
    }

    pub(crate) fn prune(&mut self, live: &HashSet<String>) {
        self.by_tab.retain(|id, _| live.contains(id));
        self.prune_at = self.by_tab.len().saturating_mul(2);
    }
}
