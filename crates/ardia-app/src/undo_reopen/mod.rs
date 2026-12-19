use std::time::{Duration, Instant};

use ardia_engine::recent::Ring;
use ardia_state::actions::{Action, Reopened};
use ardia_state::arrangement::Arrangement;
use ardia_state::tabs::is_new_tab_url;
use ardia_state::windows::WindowKind;
use ardia_state::{BrowserState, EntryId, TabId, WindowId};
use ardia_ui::primitives::text_editing::{FieldEditState, focused_field};

use crate::coordinator::AppCoordinator;

#[cfg_attr(target_os = "macos", path = "macos.rs")]
mod platform;

pub use platform::{forward_redo, forward_undo, key_responder_edits_text};

pub fn front_window_edits_text(state: &BrowserState, field_is_idle: bool) -> bool {
    let Some(front) = state
        .focus_order
        .first()
        .and_then(|id| state.window(id.as_str()))
    else {
        return false;
    };
    if !front.kind.has_tabs() {
        return true;
    }
    let tab = state.active_tab(front.id.as_str());
    let peek = state
        .shown_peek(front.id.as_str())
        .and_then(|card| state.tab(card.tab_id.as_str()));
    let idle_new_tab_box = field_is_idle && tab.is_some_and(|t| is_new_tab_url(&t.url));
    let finds = tab.into_iter().chain(peek).any(|t| t.live.find.open);
    finds || (front.chrome.command_bar.open && !idle_new_tab_box)
}

fn focused_field_is_idle(has_step: fn(&FieldEditState) -> bool) -> bool {
    focused_field().is_some_and(|field| !field.has_text && !has_step(&field))
}

pub fn history_key_acts_on_tabs(
    state: &BrowserState,
    page_edits_text: bool,
    field_is_idle: bool,
    has_step: bool,
) -> bool {
    state.settings.undo_reopens_closed_tab
        && has_step
        && !page_edits_text
        && !front_window_edits_text(state, field_is_idle)
        && crate::menu_bridge::focused_window(state).is_some()
}

const REMEMBERED_MOVES: usize = 50;
const MAX_REDO: usize = REMEMBERED_MOVES
    + ardia_state::closed::MAX_CLOSED_TABS
    + ardia_state::closed::MAX_CLOSED_GROUPS
    + ardia_state::closed::MAX_CLOSED_WINDOWS;
const ONE_GESTURE: Duration = Duration::from_millis(100);

pub struct SidebarMove {
    before: Arrangement,
    after: Arrangement,
    newest_closed: Option<EntryId>,
    at: Instant,
}

enum Redoable {
    Close(Reopened),
    Move(SidebarMove),
}

#[derive(Default)]
pub struct KeyHistory {
    moves: Ring<SidebarMove, REMEMBERED_MOVES>,
    redo: Ring<Redoable, MAX_REDO>,
}

impl KeyHistory {
    fn record(&mut self, before: Arrangement, state: &BrowserState, at: Instant) {
        let Some(after) = before.current(state) else {
            return;
        };
        if after == before || !after.same_tabs(&before) {
            return;
        }
        self.redo.clear();
        let newest_closed = newest_closed_id(state, &before);
        if let Some(last) = self.moves.back_mut()
            && at.duration_since(last.at) < ONE_GESTURE
            && last.after == before
        {
            last.after = after;
            last.at = at;
            return;
        }
        self.moves.push(SidebarMove {
            before,
            after,
            newest_closed,
            at,
        });
    }

    fn next_move_back(&self, state: &BrowserState) -> Option<Action> {
        let last = self.moves.back()?;
        if newest_closed_id(state, &last.after) != last.newest_closed {
            return None;
        }
        step_between(state, &last.after, &last.before)
    }

    fn next_redo(&mut self, state: &BrowserState) -> Option<Action> {
        while let Some(last) = self.redo.back() {
            let next = match last {
                Redoable::Close(reopened) => close_again(state, reopened),
                Redoable::Move(moved) => step_between(state, &moved.before, &moved.after),
            };
            if next.is_some() {
                return next;
            }
            self.redo.pop_back();
        }
        None
    }

    fn forget_redo_after(&mut self, state: &BrowserState, action: &Action) {
        if asks_to_close(action) && self.next_redo(state).as_ref() != Some(action) {
            self.redo.clear();
        }
    }

    fn moved_back(&mut self) {
        if let Some(moved) = self.moves.pop_back() {
            self.redo.push(Redoable::Move(moved));
        }
    }

    fn moved_again(&mut self, state: &BrowserState) {
        match self.redo.pop_back() {
            Some(Redoable::Move(mut moved)) => {
                moved.newest_closed = newest_closed_id(state, &moved.after);
                moved.at = Instant::now() - ONE_GESTURE;
                self.moves.push(moved);
            }
            Some(other) => self.redo.push(other),
            None => {}
        }
    }

    fn reopened(&mut self, tabs: &[(TabId, TabId)], reopened: Reopened) {
        let redo = self.redo.iter_mut().filter_map(|step| match step {
            Redoable::Move(moved) => Some(moved),
            Redoable::Close(_) => None,
        });
        for moved in self.moves.iter_mut().chain(redo) {
            for (old, new) in tabs {
                moved.before.rename_tab(old, new);
                moved.after.rename_tab(old, new);
            }
        }
        self.redo.push(Redoable::Close(reopened));
    }
}

fn in_window(step: &Action, window: Option<&WindowId>) -> bool {
    match step {
        Action::Rearrange { from, .. } => Some(&from.window) == window,
        _ => true,
    }
}

fn step_between(state: &BrowserState, from: &Arrangement, to: &Arrangement) -> Option<Action> {
    (from.current(state).as_ref() == Some(from)).then(|| Action::Rearrange {
        from: Box::new(from.clone()),
        to: Box::new(to.clone()),
    })
}

fn newest_closed_id(state: &BrowserState, arrangement: &Arrangement) -> Option<EntryId> {
    state
        .newest_closed(Some(&arrangement.window))
        .map(|entry| entry.id().clone())
}

fn close_again(state: &BrowserState, reopened: &Reopened) -> Option<Action> {
    match reopened {
        Reopened::Tab(tab) => {
            let open = state.tabs.get(tab)?;
            let window = &open.window_id;
            if open.page.is_asleep()
                && state.in_pinned_container(tab.as_str())
                && state.active_tab(window.as_str()).map(|t| &t.id) != Some(tab)
            {
                return None;
            }
            if state.window(window.as_str())?.kind == WindowKind::LittleArdia {
                return Some(Action::CloseWindow {
                    window: window.clone(),
                });
            }
            Some(Action::CloseTabs {
                tabs: vec![tab.clone()],
                last_closes_window: !crate::close_warnings::leaves_empty_window(state, tab),
            })
        }
        Reopened::Window(window) => {
            state.window(window.as_str())?;
            Some(Action::CloseWindow {
                window: window.clone(),
            })
        }
        Reopened::Group(group) => {
            state.groups.get(group)?;
            Some(Action::CloseGroup {
                group: group.clone(),
            })
        }
    }
}

fn asks_to_close(action: &Action) -> bool {
    matches!(
        action,
        Action::CloseTabs { .. }
            | Action::CloseWindow { .. }
            | Action::CloseGroup { .. }
            | Action::DeleteGroup { .. }
            | Action::ClearUnpinned { .. }
            | Action::CloseDuplicateTabs { .. }
            | Action::UnloadTopApp { .. }
            | Action::RemoveClosedPin { .. }
    )
}

impl AppCoordinator {
    pub(crate) fn note_close_request(&self, action: &Action) {
        let mut history = self.key_history.lock();
        if !history.redo.is_empty() {
            history.forget_redo_after(&self.store().snapshot(), action);
        }
    }

    pub(crate) fn arrangement_before(&self, action: &Action) -> Option<Arrangement> {
        let state = self.store().snapshot();
        if !state.settings.undo_reopens_closed_tab {
            return None;
        }
        Arrangement::touched_by(&state, action)
    }

    pub(crate) fn remember_move(&self, before: Arrangement) {
        let state = self.store().snapshot();
        self.key_history
            .lock()
            .record(before, &state, Instant::now());
    }

    pub fn undo_or_reopen_closed_tab(&self) {
        let state = self.store().snapshot();
        let front = crate::menu_bridge::focused_window(&state);
        let move_back = self
            .key_history
            .lock()
            .next_move_back(&state)
            .filter(|step| in_window(step, front.as_ref()));
        let can_step = move_back.is_some() || self.command_enabled("reopenClosedTab", None);
        let idle = focused_field_is_idle(|field| field.can_undo);
        if !history_key_acts_on_tabs(&state, key_responder_edits_text(), idle, can_step) {
            forward_undo();
            return;
        }
        if let Some(move_back) = move_back {
            match self.dispatch_action(move_back) {
                Ok(_) => {
                    self.key_history.lock().moved_back();
                    ardia_telemetry::counts::count("undo_key_sidebar_moves");
                }
                Err(problem) => log::debug!("undo couldn't move the sidebar back: {problem}"),
            }
            return;
        }
        let window = crate::menu_bridge::focused_window(&state);
        match self.dispatch_action(Action::ReopenClosed { window }) {
            Ok(outcome) => {
                if let Some(reopened) = outcome.reopened {
                    self.key_history
                        .lock()
                        .reopened(&outcome.reopened_tabs, reopened);
                    ardia_telemetry::counts::count("undo_key_reopens");
                }
            }
            Err(problem) => log::debug!("undo found no closed tab to reopen: {problem}"),
        }
    }

    pub fn redo_or_close_reopened_tab(&self) {
        let state = self.store().snapshot();
        let front = crate::menu_bridge::focused_window(&state);
        let redo = self
            .key_history
            .lock()
            .next_redo(&state)
            .filter(|step| in_window(step, front.as_ref()));
        let idle = focused_field_is_idle(|field| field.can_redo);
        let acts =
            history_key_acts_on_tabs(&state, key_responder_edits_text(), idle, redo.is_some());
        let Some(redo) = redo.filter(|_| acts) else {
            forward_redo();
            return;
        };
        let moves = matches!(redo, Action::Rearrange { .. });
        match self.dispatch_action(redo) {
            Ok(_) if moves => {
                let after = self.store().snapshot();
                self.key_history.lock().moved_again(&after);
                ardia_telemetry::counts::count("redo_key_sidebar_moves");
            }
            Ok(_) => ardia_telemetry::counts::count("redo_key_recloses"),
            Err(problem) => log::debug!("redo couldn't run: {problem}"),
        }
    }
}

#[cfg(test)]
mod tests;
