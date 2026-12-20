use std::rc::Rc;
use std::sync::Arc;

use ardia_state::tabs::Tab;
use ardia_state::windows::BrowserWindow;
use ardia_state::{BrowserState, ProfileId};

use super::{Entry, Sections, build_sections};

struct SectionsMemo {
    window: Arc<BrowserWindow>,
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
        if let Some(index) = memo
            .iter()
            .rposition(|m| m.window.id == view.id && m.sections.profile.as_ref() == Some(shows))
        {
            let mut previous = memo.remove(index);
            if previous.keeps(view, shows, state) {
                previous.window = Arc::clone(view);
                let sections = Rc::clone(&previous.sections);
                memo.push(previous);
                return sections;
            }
        }
        let generation = next_generation();
        let sections = Rc::new(Sections {
            generation,
            structural_generation: generation,
            profile: Some(shows.clone()),
            ..build_sections(state, window, Some(shows))
        });
        push_bounded(
            memo,
            SectionsMemo {
                window: Arc::clone(view),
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
    fn keeps(
        &mut self,
        view: &Arc<BrowserWindow>,
        shows: &ProfileId,
        state: &BrowserState,
    ) -> bool {
        let same_rows = Arc::ptr_eq(&self.window, view)
            || crate::window::active_switch::sections_keep_across(&self.window, view, state);
        same_rows
            && Arc::ptr_eq(&self.groups, &state.groups)
            && Arc::ptr_eq(&self.splits, &state.splits)
            && self.hides_empty_cards == state.new_tab_opens_bar()
            && self.refresh_tabs(state, shows)
    }

    fn refresh_tabs(&mut self, state: &BrowserState, shows: &ProfileId) -> bool {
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
            if &new.profile_id == shows {
                if new.live.peek != old.live.peek
                    || state.hidden_empty_card(new) != state.hidden_empty_card(old)
                    || new.live_item.is_some() != old.live_item.is_some()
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
    let Tab {
        id: old_id,
        window_id: old_window_id,
        profile_id: old_profile_id,
        profile_generation: old_profile_generation,
        url: old_url,
        title: old_title,
        favicon: old_favicon,
        pin: old_pin,
        muted: old_muted,
        zoom: old_zoom,
        custom_title: old_custom_title,
        custom_icon: old_custom_icon,
        tile_letters: old_tile_letters,
        pinned_url: old_pinned_url,
        pinned_favicon: old_pinned_favicon,
        reopen_at_pinned_url: old_reopen_at_pinned_url,
        page: old_page,
        opener_id: old_opener_id,
        close_return_to: old_close_return_to,
        link_opener_id: old_link_opener_id,
        live_item: old_live_item,
        pin_key: old_pin_key,
        container_id: old_container_id,
        engine: old_engine,
        chrome_opened: old_chrome_opened,
        created_at: old_created_at,
        last_active_at: _,
        restored_at: old_restored_at,
        unseen: old_unseen,
        live: old_live,
        extra: old_extra,
    } = old;
    old_id == &new.id
        && old_window_id == &new.window_id
        && old_profile_id == &new.profile_id
        && old_profile_generation == &new.profile_generation
        && old_url == &new.url
        && old_title == &new.title
        && old_favicon == &new.favicon
        && old_pin == &new.pin
        && old_muted == &new.muted
        && old_zoom == &new.zoom
        && old_custom_title == &new.custom_title
        && old_custom_icon == &new.custom_icon
        && old_tile_letters == &new.tile_letters
        && old_pinned_url == &new.pinned_url
        && old_pinned_favicon == &new.pinned_favicon
        && old_reopen_at_pinned_url == &new.reopen_at_pinned_url
        && old_page == &new.page
        && old_opener_id == &new.opener_id
        && old_close_return_to == &new.close_return_to
        && old_link_opener_id == &new.link_opener_id
        && old_live_item == &new.live_item
        && old_pin_key == &new.pin_key
        && old_container_id == &new.container_id
        && old_engine == &new.engine
        && old_chrome_opened == &new.chrome_opened
        && old_created_at == &new.created_at
        && old_restored_at == &new.restored_at
        && old_unseen == &new.unseen
        && old_live == &new.live
        && old_extra == &new.extra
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
