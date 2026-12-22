use std::time::Duration;

use ardia_engine::PageFrame;
use ardia_state::TabId;
use ardia_state::settings::SettingsPatch;
use ardia_state::windows::Popover;
use gpui::{AnyWindowHandle, AppContext as _, TestAppContext};

use super::support::{Browser, SteppedClock, activate, bar_open, handle_of, other_window};
use crate::window::switch_hold::{LOST_DRAW_TIMEOUT, SWITCH_HOLD_MAX};

const HOURS: u64 = 8;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Step {
    SwitchToAColdPage,
    SwitchToADrawnPage,
    OpenDownloads,
    ClosePopover,
    TurnTheDisplayOff,
    TurnTheDisplayOn,
    GoToAnotherSpace,
    ComeBack,
    CloseTheOtherWindow,
    LeaveTheBarOpen,
}

const ALL: [Step; 10] = [
    Step::SwitchToAColdPage,
    Step::SwitchToADrawnPage,
    Step::OpenDownloads,
    Step::ClosePopover,
    Step::TurnTheDisplayOff,
    Step::TurnTheDisplayOn,
    Step::GoToAnotherSpace,
    Step::ComeBack,
    Step::CloseTheOtherWindow,
    Step::LeaveTheBarOpen,
];

struct Soak {
    browser: Browser,
    tabs: [TabId; 2],
    other: Option<AnyWindowHandle>,
    mark: u64,
    display_on: bool,
    from_menu: bool,
}

impl Soak {
    fn start(cx: &mut TestAppContext) -> Self {
        let browser = Browser::open(cx);
        browser.patch(cx, SettingsPatch::new().set("newTabOpens", "commandBar"));
        let tabs = ["https://first.example/a", "https://second.example/b"]
            .map(|url| browser.new_tab(cx, url));
        for (tab, view) in tabs.iter().zip([0x4100_0100, 0x4100_0200]) {
            browser
                .host
                .set_native_views(tab.clone(), Some(handle_of(view)), None);
        }
        browser.redraw(cx);
        Soak {
            browser,
            tabs,
            other: None,
            mark: 10,
            display_on: true,
            from_menu: false,
        }
    }

    fn switch(&mut self, cx: &mut TestAppContext, cold: bool) {
        let next = usize::from(self.browser.active() == self.tabs[0]);
        self.mark += 1;
        self.browser.host.set_page_frame(
            self.tabs[next].clone(),
            Some(PageFrame {
                mark: self.mark,
                widget_hidden: cold,
            }),
        );
        self.browser.activate_tab(cx, &self.tabs[next]);
    }

    fn light_display(&mut self, cx: &mut TestAppContext, on: bool) {
        self.display_on = on;
        cx.set_loses_draws(self.browser.handle.into(), !on);
        if on {
            self.browser.redraw(cx);
        }
    }

    fn take(&mut self, cx: &mut TestAppContext, step: Step) {
        match step {
            Step::SwitchToAColdPage => self.switch(cx, true),
            Step::SwitchToADrawnPage => self.switch(cx, false),
            Step::OpenDownloads => self.browser.set_popover(cx, Some(Popover::Downloads)),
            Step::ClosePopover => self.browser.set_popover(cx, None),
            Step::TurnTheDisplayOff => self.light_display(cx, false),
            Step::TurnTheDisplayOn => self.light_display(cx, true),
            Step::GoToAnotherSpace => {
                let other = *self.other.get_or_insert_with(|| other_window(cx));
                activate(cx, other);
            }
            Step::ComeBack => activate(cx, self.browser.handle.into()),
            Step::CloseTheOtherWindow => {
                if let Some(other) = self.other.take() {
                    cx.update_window(other, |_, window, _| window.remove_window())
                        .expect("the other window is open");
                    activate(cx, self.browser.handle.into());
                }
            }
            Step::LeaveTheBarOpen => self.press_new_tab(cx),
        }
    }

    fn press_new_tab(&mut self, cx: &mut TestAppContext) {
        self.from_menu = !self.from_menu;
        if self.from_menu {
            let command = Popover::Custom("command:newTab".into());
            self.browser.set_popover(cx, Some(command));
        } else {
            self.browser.keys(cx, "cmd-t");
        }
    }

    fn pass(&self, cx: &mut TestAppContext, time: Duration) {
        crate::sidebar::motion_clock::advance(time);
        cx.executor().advance_clock(time);
        cx.run_until_parked();
    }

    fn check(&mut self, cx: &mut TestAppContext, path: &dyn std::fmt::Debug) {
        if bar_open(&self.browser, cx) {
            self.press_new_tab(cx);
            assert!(!bar_open(&self.browser, cx), "Cmd+T closes it: {path:?}");
        }
        self.press_new_tab(cx);
        let shown = self.browser.state();
        let window = shown.window(self.browser.window.as_str()).unwrap();
        assert!(window.chrome.command_bar.open, "Cmd+T opens it: {path:?}");
        assert!(bar_open(&self.browser, cx), "the window heard: {path:?}");
        if self.display_on {
            assert!(
                self.browser.bounds(cx, "command-panel").is_some(),
                "the bar is drawn: {path:?}"
            );
        }
        self.press_new_tab(cx);
        assert!(!bar_open(&self.browser, cx), "and closes it: {path:?}");
        self.pass(cx, SWITCH_HOLD_MAX);
        self.pass(cx, LOST_DRAW_TIMEOUT);
        assert!(
            self.browser.view(cx, |view| !view.holds_a_switch()),
            "no hold outlives its limit: {path:?}"
        );
    }
}

#[gpui::test]
fn new_tab_opens_the_bar_after_every_three_things_that_can_happen(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    let mut soak = Soak::start(cx);
    for code in 0..ALL.len().pow(3) {
        let path = [1, 10, 100].map(|unit| ALL[code / unit % ALL.len()]);
        for step in path {
            soak.take(cx, step);
        }
        soak.check(cx, &path);
        soak.light_display(cx, true);
    }
}

#[gpui::test]
fn new_tab_still_opens_the_bar_after_hours_of_use(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    let mut soak = Soak::start(cx);
    let mut random = 0x9e37_79b9_7f4a_7c15u64;
    let mut used = Duration::ZERO;
    let mut last = Vec::new();
    while used < Duration::from_secs(HOURS * 3600) {
        random ^= random << 13;
        random ^= random >> 7;
        random ^= random << 17;
        let step = ALL[(random % ALL.len() as u64) as usize];
        let time = Duration::from_millis((random >> 32) % 60_000);
        soak.take(cx, step);
        soak.pass(cx, time);
        used += time;
        last.push(step);
        if last.len() > 8 {
            last.remove(0);
        }
        soak.check(cx, &(used, &last));
    }
}
