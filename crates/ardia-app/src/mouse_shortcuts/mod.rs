use std::collections::{HashMap, HashSet};
use std::sync::{Mutex, OnceLock, Weak};

use ardia_state::{TabId, WindowId};

use crate::coordinator::{AppCoordinator, ShellEffect};

#[cfg_attr(target_os = "macos", path = "macos.rs")]
mod platform;

#[cfg(target_os = "macos")]
pub(crate) use crate::host_window::backend::ns_window_of;
pub use platform::{install, window_number_of};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MouseEventKind {
    Down,
    Dragged,
    Up,
}

#[derive(Default)]
pub struct HeldButtons(HashSet<i64>);

impl HeldButtons {
    pub fn swallows(
        &mut self,
        kind: MouseEventKind,
        button: i64,
        command: impl FnOnce() -> Option<String>,
    ) -> Option<Option<String>> {
        match kind {
            MouseEventKind::Down => {
                self.0.remove(&button);
                let found = command()?;
                self.0.insert(button);
                Some(Some(found))
            }
            MouseEventKind::Dragged => self.0.contains(&button).then_some(None),
            MouseEventKind::Up => self.0.remove(&button).then_some(None),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PageDirection {
    Back,
    Forward,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PressVerdict {
    Pass,
    Swallow,
    Navigate(TabId, PageDirection),
}

pub fn page_direction(button: i64) -> Option<PageDirection> {
    match button {
        3 => Some(PageDirection::Back),
        4 => Some(PageDirection::Forward),
        _ => None,
    }
}

#[derive(Default)]
pub struct PagePresses(HashMap<i64, TabId>);

impl PagePresses {
    pub fn verdict(
        &mut self,
        kind: MouseEventKind,
        button: i64,
        lands_on: impl FnOnce() -> Option<TabId>,
        shown: impl FnOnce(&TabId) -> bool,
    ) -> PressVerdict {
        let Some(direction) = page_direction(button) else {
            return PressVerdict::Pass;
        };
        match kind {
            MouseEventKind::Down => match lands_on() {
                Some(tab) => {
                    self.0.insert(button, tab);
                    PressVerdict::Swallow
                }
                None => {
                    self.0.remove(&button);
                    PressVerdict::Pass
                }
            },
            MouseEventKind::Dragged if self.0.contains_key(&button) => PressVerdict::Swallow,
            MouseEventKind::Dragged => PressVerdict::Pass,
            MouseEventKind::Up => match self.0.remove(&button) {
                Some(tab) if shown(&tab) => PressVerdict::Navigate(tab, direction),
                Some(_) => PressVerdict::Swallow,
                None => PressVerdict::Pass,
            },
        }
    }
}

fn page_presses() -> &'static Mutex<PagePresses> {
    static PRESSES: OnceLock<Mutex<PagePresses>> = OnceLock::new();
    PRESSES.get_or_init(|| Mutex::new(PagePresses::default()))
}

fn coordinator() -> &'static OnceLock<Weak<AppCoordinator>> {
    static COORDINATOR: OnceLock<Weak<AppCoordinator>> = OnceLock::new();
    &COORDINATOR
}

fn held() -> &'static Mutex<HeldButtons> {
    static HELD: OnceLock<Mutex<HeldButtons>> = OnceLock::new();
    HELD.get_or_init(|| Mutex::new(HeldButtons::default()))
}

pub fn target_window(state: &ardia_state::BrowserState) -> Option<WindowId> {
    crate::menu_bridge::focused_window(state)
}

pub fn pick_window(
    under_pointer: Option<WindowId>,
    front: Option<WindowId>,
    is_browser: impl Fn(&WindowId) -> bool,
) -> Option<WindowId> {
    under_pointer.filter(|window| is_browser(window)).or(front)
}

pub fn handle(
    kind: MouseEventKind,
    button: i64,
    flags: u64,
    in_settings: bool,
    window_number: Option<isize>,
    lands_on: impl FnOnce() -> Option<TabId>,
) -> bool {
    let Some(me) = coordinator().get().and_then(Weak::upgrade) else {
        return false;
    };
    let Ok(mut held) = held().lock() else {
        return false;
    };
    let decided = held.swallows(kind, button, || {
        if in_settings {
            return None;
        }
        let state = me.store.snapshot();
        let table = ardia_ui::keybindings::MouseShortcutTable::of(&state);
        table.command(button, flags).map(str::to_owned)
    });
    drop(held);
    match decided {
        None => {
            let Ok(mut presses) = page_presses().lock() else {
                return false;
            };
            let verdict =
                presses.verdict(kind, button, lands_on, crate::webkit::page::shown_in_window);
            drop(presses);
            match verdict {
                PressVerdict::Pass => false,
                PressVerdict::Swallow => true,
                PressVerdict::Navigate(tab, direction) => {
                    me.navigate_from_page(tab, direction);
                    true
                }
            }
        }
        Some(None) => true,
        Some(Some(command)) => {
            let state = me.store.snapshot();
            if let Some(window) = target_window(&state) {
                match button {
                    2 => ardia_telemetry::counts::count("mouse_shortcut_runs_middle"),
                    3 => ardia_telemetry::counts::count("mouse_shortcut_runs_button4"),
                    4 => ardia_telemetry::counts::count("mouse_shortcut_runs_button5"),
                    _ => {}
                }
                me.effect(ShellEffect::RunCommand {
                    window,
                    window_number,
                    command,
                    mouse_flags: Some(flags),
                });
            }
            true
        }
    }
}

impl AppCoordinator {
    pub(crate) fn navigate_from_page(&self, tab: TabId, direction: PageDirection) {
        use ardia_ui::{HostCommand, UiHost};
        let state = self.store.snapshot();
        let Some(listed) = state.tab(tab.as_str()) else {
            return;
        };
        let can_go = match direction {
            PageDirection::Back => listed.live.can_go_back || self.back_to_new_tab(&tab),
            PageDirection::Forward => listed.live.can_go_forward,
        };
        if !can_go {
            return;
        }
        let webkit = crate::webkit::page::has(&tab);
        match direction {
            PageDirection::Back => self.send(HostCommand::GoBack(tab)),
            PageDirection::Forward => self.send(HostCommand::GoForward(tab)),
        }
        if webkit {
            crate::webkit::telemetry::note_webkit_count("mouseNavigation");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        HeldButtons, MouseEventKind, PageDirection, PagePresses, PressVerdict, TabId, WindowId,
        pick_window,
    };

    #[test]
    fn the_window_under_the_pointer_wins_when_it_is_a_browser_window() {
        let front = Some(WindowId::new("front"));
        let under = Some(WindowId::new("under"));
        assert_eq!(pick_window(under.clone(), front.clone(), |_| true), under);
        assert_eq!(pick_window(under, front.clone(), |_| false), front);
        assert_eq!(pick_window(None, front.clone(), |_| true), front);
    }

    #[test]
    fn back_and_forward_on_a_webkit_page_are_swallowed_and_navigate_on_release() {
        let page = TabId::new("webkit");
        let mut presses = PagePresses::default();
        let on_page = || Some(TabId::new("webkit"));
        assert_eq!(
            presses.verdict(MouseEventKind::Down, 3, on_page, |_| true),
            PressVerdict::Swallow
        );
        assert_eq!(
            presses.verdict(MouseEventKind::Dragged, 3, || None, |_| true),
            PressVerdict::Swallow
        );
        assert_eq!(
            presses.verdict(MouseEventKind::Up, 3, || None, |_| true),
            PressVerdict::Navigate(page.clone(), PageDirection::Back)
        );
        assert_eq!(
            presses.verdict(MouseEventKind::Up, 3, || None, |_| true),
            PressVerdict::Pass,
            "an orphan release is left alone"
        );
        assert_eq!(
            presses.verdict(MouseEventKind::Down, 4, on_page, |_| true),
            PressVerdict::Swallow
        );
        assert_eq!(
            presses.verdict(MouseEventKind::Up, 4, || None, |_| true),
            PressVerdict::Navigate(page, PageDirection::Forward)
        );
    }

    #[test]
    fn a_press_off_the_page_a_hidden_page_and_other_buttons_never_navigate() {
        let mut presses = PagePresses::default();
        assert_eq!(
            presses.verdict(MouseEventKind::Down, 3, || None, |_| true),
            PressVerdict::Pass
        );
        assert_eq!(
            presses.verdict(MouseEventKind::Dragged, 3, || None, |_| true),
            PressVerdict::Pass
        );
        assert_eq!(
            presses.verdict(MouseEventKind::Up, 3, || None, |_| true),
            PressVerdict::Pass
        );
        assert_eq!(
            presses.verdict(MouseEventKind::Down, 3, || Some(TabId::new("t")), |_| true),
            PressVerdict::Swallow
        );
        assert_eq!(
            presses.verdict(MouseEventKind::Up, 3, || None, |_| false),
            PressVerdict::Swallow,
            "a page that left its window by the release is not navigated"
        );
        for button in [0, 1, 2, 5] {
            assert_eq!(
                presses.verdict(
                    MouseEventKind::Down,
                    button,
                    || Some(TabId::new("t")),
                    |_| true
                ),
                PressVerdict::Pass
            );
        }
    }

    #[test]
    fn a_bound_button_swallows_its_drag_and_release_but_not_others() {
        let mut held = HeldButtons::default();
        assert_eq!(
            held.swallows(MouseEventKind::Down, 2, || Some("newTab".into())),
            Some(Some("newTab".into()))
        );
        assert_eq!(
            held.swallows(MouseEventKind::Dragged, 2, || None),
            Some(None)
        );
        assert_eq!(held.swallows(MouseEventKind::Up, 2, || None), Some(None));
        assert_eq!(held.swallows(MouseEventKind::Up, 2, || None), None);
        assert_eq!(held.swallows(MouseEventKind::Down, 3, || None), None);
        assert_eq!(held.swallows(MouseEventKind::Up, 3, || None), None);
    }
}
