use ardia_state::TabId;
use gpui::{TestAppContext, VisualTestContext, point, px};

use super::support::{
    Browser, activate, advance_frames as frames, row_selector, send_and_park as send,
};
use crate::mock::keyboard::KeyboardHolder;
use crate::msg::{MenuTarget, Msg, RenameTarget};
use crate::sidebar::tab_switcher;

const HELD_PRESS_FRAMES: usize = 6;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Event {
    PageClicked,
    AddressPressed,
    SidebarPressed,
    AddressKey,
    FindKey,
    SearchTabs,
    SwitcherKey,
    SwitcherPicks,
    NewTabKey,
    RowPressed,
    RenameStarts,
    Escape,
    TabSwitched,
    MenuOpened,
    WindowLeft,
    WindowReturned,
}

const EVENTS: [Event; 16] = [
    Event::PageClicked,
    Event::AddressPressed,
    Event::SidebarPressed,
    Event::AddressKey,
    Event::FindKey,
    Event::SearchTabs,
    Event::SwitcherKey,
    Event::SwitcherPicks,
    Event::NewTabKey,
    Event::RowPressed,
    Event::RenameStarts,
    Event::Escape,
    Event::TabSwitched,
    Event::MenuOpened,
    Event::WindowLeft,
    Event::WindowReturned,
];

const MOVERS: [Event; 10] = [
    Event::PageClicked,
    Event::AddressPressed,
    Event::SidebarPressed,
    Event::AddressKey,
    Event::FindKey,
    Event::SwitcherKey,
    Event::RowPressed,
    Event::Escape,
    Event::TabSwitched,
    Event::WindowReturned,
];

fn every_run<const LENGTH: usize>(events: &[Event]) -> Vec<Event> {
    let mut seen = std::collections::HashSet::new();
    let mut sequence = vec![0; LENGTH - 1];
    while let Some(next) = (0..events.len()).rev().find(|next| {
        let mut run = sequence[sequence.len() + 1 - LENGTH..].to_vec();
        run.push(*next);
        seen.insert(run)
    }) {
        sequence.push(next);
    }
    assert_eq!(seen.len(), events.len().pow(LENGTH as u32));
    sequence.into_iter().map(|index| events[index]).collect()
}

struct Desk {
    browser: Browser,
    tabs: [TabId; 2],
    person_uses_ardia: std::cell::Cell<bool>,
}

impl Desk {
    fn open(cx: &mut TestAppContext) -> Self {
        let browser = Browser::open_on_with(cx, ardia_state::platform::Platform::Windows, |host| {
            host.enable_viewless_page_slots();
        });
        activate(cx, browser.handle.into());
        let tabs = [
            browser.new_tab(cx, "https://first.example/"),
            browser.new_tab(cx, "https://second.example/"),
        ];
        browser.redraw(cx);
        browser.settle_rows(cx);
        frames(&browser, cx, 4);
        Self {
            browser,
            tabs,
            person_uses_ardia: std::cell::Cell::new(true),
        }
    }

    fn window_deactivates(&self, cx: &mut TestAppContext) {
        VisualTestContext::from_window(self.browser.handle.into(), cx).deactivate_window();
    }

    fn window_activates(&self, cx: &mut TestAppContext) {
        self.person_uses_ardia.set(true);
        self.browser.host.give_keyboard_to(KeyboardHolder::Ardia);
        activate(cx, self.browser.handle.into());
    }

    fn page_clicked(&self, cx: &mut TestAppContext) {
        self.person_uses_ardia.set(false);
        self.window_deactivates(cx);
        self.browser.host.give_keyboard_to(KeyboardHolder::Page);
    }

    fn pressed(&self, cx: &mut TestAppContext, selector: &'static str) {
        let Some(at) = self
            .browser
            .bounds(cx, selector)
            .map(|drawn| drawn.center())
        else {
            return;
        };
        self.window_activates(cx);
        let mut visual = self.browser.visual(cx);
        visual.simulate_mouse_down(at, gpui::MouseButton::Left, gpui::Modifiers::none());
        frames(&self.browser, cx, HELD_PRESS_FRAMES);
        let mut visual = self.browser.visual(cx);
        visual.simulate_mouse_up(at, gpui::MouseButton::Left, gpui::Modifiers::none());
        visual.run_until_parked();
    }

    fn focused(&self, cx: &mut TestAppContext) -> Option<gpui::FocusHandle> {
        self.browser.update(cx, |_, window, cx| window.focused(cx))
    }

    fn switcher_open(&self) -> bool {
        tab_switcher::is_open(self.browser.window.as_str())
    }

    fn reserved_key(&self, cx: &mut TestAppContext, keys: &str) {
        let from_page = self.browser.host.page_has_keyboard();
        let before = self.focused(cx);
        self.window_activates(cx);
        self.browser.keys(cx, keys);
        if from_page && self.focused(cx) == before && !self.switcher_open() {
            self.page_clicked(cx);
        }
    }

    fn other_tab(&self) -> &TabId {
        let active = self.browser.active();
        self.tabs
            .iter()
            .find(|tab| **tab != active)
            .expect("two tabs are open")
    }

    fn happen(&self, cx: &mut TestAppContext, event: Event) {
        let browser = &self.browser;
        match event {
            Event::PageClicked => self.page_clicked(cx),
            Event::AddressPressed => self.pressed(cx, "url-field"),
            Event::SidebarPressed => self.pressed(cx, "sidebar-empty"),
            Event::RowPressed => self.pressed(cx, row_selector(self.other_tab())),
            Event::AddressKey => self.reserved_key(cx, "ctrl-l"),
            Event::SearchTabs => self.reserved_key(cx, "ctrl-shift-a"),
            Event::SwitcherKey => self.reserved_key(cx, "ctrl-tab"),
            Event::NewTabKey if browser.tab_count() > 4 => {
                let active = browser.active();
                if self.tabs.contains(&active) {
                    return;
                }
                self.reserved_key(cx, "ctrl-w");
            }
            Event::NewTabKey => self.reserved_key(cx, "ctrl-t"),
            Event::FindKey => {
                self.person_uses_ardia.set(true);
                browser.keys(cx, "ctrl-f");
            }
            Event::SwitcherPicks if self.switcher_open() => browser.keys(cx, "enter"),
            Event::SwitcherPicks => {}
            Event::Escape if browser.host.page_has_keyboard() => {}
            Event::Escape => browser.keys(cx, "escape"),
            Event::RenameStarts => {
                self.window_activates(cx);
                let tab = RenameTarget::Tab(self.tabs[0].clone());
                send(browser, cx, Msg::Rename(Some(tab)));
            }
            Event::TabSwitched => browser.activate_tab(cx, self.other_tab()),
            Event::MenuOpened => {
                self.window_activates(cx);
                let tab = MenuTarget::Tab(self.tabs[0].clone());
                send(browser, cx, Msg::Menu(Some((tab, point(px(60.), px(80.))))));
            }
            Event::WindowLeft => {
                self.person_uses_ardia.set(false);
                self.window_deactivates(cx);
                browser.host.give_keyboard_to(KeyboardHolder::Ardia);
            }
            Event::WindowReturned => self.window_activates(cx),
        }
        frames(browser, cx, 4);
    }

    fn check(&self, cx: &mut TestAppContext, trace: &[Event]) {
        let recent = &trace[trace.len().saturating_sub(4)..];
        let root = self
            .browser
            .update(cx, |view, _, cx| gpui::Focusable::focus_handle(view, cx));
        let control = self.focused(cx).is_some_and(|focused| focused != root);
        if self.person_uses_ardia.get() && (control || self.switcher_open()) {
            assert!(
                !self.browser.host.page_has_keyboard(),
                "Ardia waits for a key and the page hears it after {recent:?}"
            );
        }
    }
}

#[gpui::test]
fn typing_after_a_held_press_on_the_address_bar_never_reaches_the_page(cx: &mut TestAppContext) {
    let desk = Desk::open(cx);
    desk.page_clicked(cx);
    desk.pressed(cx, "url-field");
    assert!(
        desk.browser.view(cx, |view| view.panel.is_open()),
        "a click on the address opens the bar"
    );
    frames(&desk.browser, cx, 4);
    assert!(
        !desk.browser.host.page_has_keyboard(),
        "the page took the keyboard back while the button was down, and the bar never asked for it (#12968)"
    );
}

#[gpui::test]
fn find_takes_the_keyboard_from_the_page_before_typing(cx: &mut TestAppContext) {
    let desk = Desk::open(cx);
    let tab = desk.browser.active();
    desk.browser.host.give_keyboard_to(KeyboardHolder::Page);
    desk.browser.keys(cx, "ctrl-f");
    frames(&desk.browser, cx, 1);
    assert!(!desk.browser.host.page_has_keyboard());
    desk.browser.typed(cx, "needle");
    let state = desk.browser.state();
    assert_eq!(state.tab(tab.as_str()).unwrap().live.find.query, "needle");
}

#[gpui::test]
fn find_pressed_again_from_the_page_takes_the_keyboard_for_the_field_it_already_focused(
    cx: &mut TestAppContext,
) {
    let desk = Desk::open(cx);
    desk.browser.keys(cx, "ctrl-f");
    frames(&desk.browser, cx, 1);
    let field = desk.focused(cx);
    desk.page_clicked(cx);
    assert_eq!(
        desk.focused(cx),
        field,
        "a click in the page moves only the real keyboard"
    );
    desk.browser.keys(cx, "ctrl-f");
    frames(&desk.browser, cx, 1);
    assert!(!desk.browser.host.page_has_keyboard());
}

fn play(cx: &mut TestAppContext, events: Vec<Event>) {
    let desk = Desk::open(cx);
    let mut trace = Vec::new();
    for event in events {
        trace.push(event);
        desk.happen(cx, event);
        desk.check(cx, &trace);
    }
}

#[gpui::test]
fn no_pair_of_events_leaves_ardia_waiting_for_a_key_the_page_hears(cx: &mut TestAppContext) {
    play(cx, every_run::<2>(&EVENTS));
}

#[gpui::test]
fn no_three_moves_of_the_keyboard_leave_ardia_waiting_for_a_key_the_page_hears(
    cx: &mut TestAppContext,
) {
    play(cx, every_run::<3>(&MOVERS));
}
