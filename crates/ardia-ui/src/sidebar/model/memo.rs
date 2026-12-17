use std::rc::Rc;
use std::sync::Arc;

use ardia_state::tabs::Tab;
use ardia_state::windows::BrowserWindow;
use ardia_state::{BrowserState, ProfileId};

use super::{Entry, Sections, build_sections, has_sidebar_row};

struct SectionsMemo {
    window: Arc<BrowserWindow>,
    shows: ProfileId,
    tabs: Arc<ardia_state::state::TabMap>,
    groups: Arc<ardia_state::groups::Groups>,
    splits: Arc<ardia_state::state::SplitMap>,
    hides_empty_cards: bool,
    sections: Rc<Sections>,
}

const MEMO_LIMIT: usize = 16;

crate::window::forget::window_state! {
    static SECTIONS: Vec<SectionsMemo> where |m: &SectionsMemo, key: &str| m.window.id.as_str() == key;
}

thread_local! {
    static GENERATION: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

pub fn sections_built() -> u64 {
    GENERATION.with(std::cell::Cell::get)
}

pub fn sections_for(state: &BrowserState, window: &str, profile: Option<&ProfileId>) -> Sections {
    (*shared_sections_for(state, window, profile)).clone()
}

pub fn shared_sections(state: &BrowserState, window: &str) -> Rc<Sections> {
    shared_sections_for(state, window, None)
}

pub fn shared_sections_for(
    state: &BrowserState,
    window: &str,
    profile: Option<&ProfileId>,
) -> Rc<Sections> {
    let Some(view) = state.window(window) else {
        return Rc::new(Sections {
            profile: profile.cloned(),
            ..Sections::default()
        });
    };
    let shows = profile.unwrap_or(&view.profile_id);
    SECTIONS.with_borrow_mut(|memo| {
        let asked = |m: &SectionsMemo| m.sections.profile.as_ref() == profile;
        let same_page = |m: &SectionsMemo| &m.shows == shows;
        let picks: [&dyn Fn(&SectionsMemo) -> bool; 2] = [&asked, &same_page];
        for pick in picks {
            let Some(index) = memo.iter().rposition(|m| m.window.id == view.id && pick(m)) else {
                continue;
            };
            let mut previous = memo.remove(index);
            if previous.keeps(view, shows, state) {
                previous.window = Arc::clone(view);
                if previous.sections.profile.as_ref() == profile {
                    let sections = Rc::clone(&previous.sections);
                    memo.push(previous);
                    return sections;
                }
                let alias = Rc::new(Sections {
                    profile: profile.cloned(),
                    ..(*previous.sections).clone()
                });
                let entry = previous.with_sections(Rc::clone(&alias));
                memo.push(previous);
                push_bounded(memo, entry);
                return alias;
            }
            if &previous.shows != shows {
                memo.push(previous);
            }
        }
        let generation = next_generation();
        let sections = Rc::new(Sections {
            generation,
            structural_generation: generation,
            profile: profile.cloned(),
            ..build_sections(state, window, profile)
        });
        push_bounded(
            memo,
            SectionsMemo {
                window: Arc::clone(view),
                shows: shows.clone(),
                tabs: Arc::clone(&state.tabs),
                groups: Arc::clone(&state.groups),
                splits: Arc::clone(&state.splits),
                hides_empty_cards: state.new_tab_opens_bar(),
                sections: Rc::clone(&sections),
            },
        );
        sections
    })
}

fn push_bounded(memo: &mut Vec<SectionsMemo>, entry: SectionsMemo) {
    if memo.len() >= MEMO_LIMIT {
        memo.remove(0);
    }
    memo.push(entry);
}

fn next_generation() -> u64 {
    GENERATION.with(|g| {
        g.set(g.get() + 1);
        g.get()
    })
}

impl SectionsMemo {
    fn with_sections(&self, sections: Rc<Sections>) -> SectionsMemo {
        SectionsMemo {
            window: Arc::clone(&self.window),
            shows: self.shows.clone(),
            tabs: Arc::clone(&self.tabs),
            groups: Arc::clone(&self.groups),
            splits: Arc::clone(&self.splits),
            hides_empty_cards: self.hides_empty_cards,
            sections,
        }
    }

    fn keeps(
        &mut self,
        view: &Arc<BrowserWindow>,
        shows: &ProfileId,
        state: &BrowserState,
    ) -> bool {
        let same_rows = &self.shows == shows
            && (Arc::ptr_eq(&self.window, view)
                || crate::window::active_switch::sections_keep_across(&self.window, view, state));
        same_rows
            && Arc::ptr_eq(&self.groups, &state.groups)
            && Arc::ptr_eq(&self.splits, &state.splits)
            && self.hides_empty_cards == state.new_tab_opens_bar()
            && self.refresh_tabs(state)
    }

    fn refresh_tabs(&mut self, state: &BrowserState) -> bool {
        if Arc::ptr_eq(&self.tabs, &state.tabs) {
            return true;
        }
        let mut changed = false;
        let mut restamped = false;
        for id in &self.window.tab_ids {
            let (Some(old), Some(new)) = (self.tabs.get(id), state.tabs.get(id)) else {
                return false;
            };
            if Arc::ptr_eq(old, new) {
                continue;
            }
            if old.profile_id != new.profile_id || old.pin != new.pin {
                return false;
            }
            if new.profile_id == self.shows {
                if new.live.peek != old.live.peek
                    || state.hidden_empty_card(new) != state.hidden_empty_card(old)
                    || has_sidebar_row(state, new) != has_sidebar_row(state, old)
                {
                    return false;
                }
                if only_restamped(old, new) {
                    restamped = true;
                } else {
                    changed = true;
                }
            }
        }
        if changed || restamped {
            let sections = Rc::make_mut(&mut self.sections);
            if changed {
                sections.generation = next_generation();
            }
            for tab in &mut sections.tiles {
                refresh_tab(state, tab);
            }
            refresh_entries(state, &mut sections.pinned);
            refresh_entries(state, &mut sections.unpinned);
        }
        self.tabs = Arc::clone(&state.tabs);
        true
    }
}

fn only_restamped(old: &Tab, new: &Tab) -> bool {
    if old.last_active_at == new.last_active_at {
        return false;
    }
    let mut probe = new.clone();
    probe.last_active_at = old.last_active_at;
    probe == *old
}

fn refresh_tab(state: &BrowserState, tab: &mut Arc<Tab>) {
    if let Some(next) = state.tabs.get(&tab.id)
        && !Arc::ptr_eq(tab, next)
    {
        *tab = Arc::clone(next);
    }
}

fn refresh_entries(state: &BrowserState, entries: &mut [Entry]) {
    for entry in entries {
        match entry {
            Entry::Tab { tab, .. } => refresh_tab(state, tab),
            Entry::Split { tabs, .. } => {
                for tab in tabs {
                    refresh_tab(state, tab);
                }
            }
            Entry::Group { children, .. } => refresh_entries(state, children),
        }
    }
}
