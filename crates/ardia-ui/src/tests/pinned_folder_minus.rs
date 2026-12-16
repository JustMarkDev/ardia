use ardia_state::{Action, GroupId, TabId};
use gpui::{Modifiers, TestAppContext};

use super::support::{Browser, FRAME, SteppedClock};
use crate::sidebar::motion_clock;

struct Folder {
    _clock: SteppedClock,
    browser: Browser,
    outside: TabId,
    members: Vec<TabId>,
    group: GroupId,
}

fn pinned_folder(cx: &mut TestAppContext) -> Folder {
    let clock = SteppedClock::start();
    let browser = Browser::open(cx);
    let outside = browser.active();
    let members: Vec<TabId> = ["a", "b", "c"]
        .iter()
        .map(|name| browser.new_tab(cx, &format!("https://{name}.example/")))
        .collect();
    browser.group_tabs(cx, members.clone(), "Browsers", true);
    let group = browser
        .state()
        .group_of(members[0].as_str())
        .expect("a pinned folder")
        .id
        .clone();
    browser.redraw(cx);
    browser.settle_rows(cx);
    Folder {
        _clock: clock,
        browser,
        outside,
        members,
        group,
    }
}

impl Folder {
    fn press_minus(&self, cx: &mut TestAppContext) {
        self.browser.settle_rows(cx);
        let header = self.browser.drawn(cx, "group-header");
        let mut visual = self.browser.visual(cx);
        visual.simulate_mouse_move(header.center(), None, Modifiers::none());
        visual.run_until_parked();
        let mut frames = 0;
        while self.browser.bounds(cx, "group-close").is_none() {
            assert!(frames < 60, "hovering the folder header shows its minus");
            motion_clock::advance(FRAME);
            self.browser.redraw(cx);
            frames += 1;
        }
        self.browser.click(cx, "group-close");
        self.browser.settle_rows(cx);
    }

    fn press_strip_minus(&self, cx: &mut TestAppContext) {
        self.browser.settle_strip(cx);
        self.browser.click(cx, "strip-group-close");
        self.browser.settle_strip(cx);
    }

    fn top_strip_on(&self, cx: &mut TestAppContext, tab: TabId) {
        self.browser
            .set_tab_layout(cx, ardia_state::model::TabLayout::Top);
        self.browser.act(cx, Action::ActivateTab { tab });
        self.browser.settle_strip(cx);
    }

    fn fold(&self, cx: &mut TestAppContext, collapsed: bool) {
        self.browser.update_group(
            cx,
            &self.group,
            ardia_state::GroupPatch {
                collapsed: Some(collapsed),
                ..ardia_state::GroupPatch::default()
            },
        );
        self.browser.redraw(cx);
    }

    fn open_members(&self) -> Vec<TabId> {
        let state = self.browser.state();
        self.members
            .iter()
            .filter(|t| state.tab(t.as_str()).is_some_and(|t| t.page.has_page()))
            .cloned()
            .collect()
    }

    fn collapsed(&self) -> bool {
        self.browser.state().groups[&self.group].collapsed
    }

    fn shows_row(&self, cx: &mut TestAppContext, tab: &TabId) -> bool {
        self.browser
            .bounds(cx, super::support::tab_row_selector(tab))
            .is_some()
    }
}

#[gpui::test]
fn the_minus_unloads_and_folds_a_folder_whose_tabs_are_off_screen(cx: &mut TestAppContext) {
    let f = pinned_folder(cx);
    f.browser.activate_tab(cx, &f.outside);
    f.press_minus(cx);
    assert!(f.open_members().is_empty());
    assert!(f.collapsed());
    assert_eq!(f.browser.active(), f.outside);
    for tab in &f.members {
        assert!(!f.shows_row(cx, tab));
    }
}

#[gpui::test]
fn the_minus_folds_to_the_tab_on_screen_then_unloads_it(cx: &mut TestAppContext) {
    let f = pinned_folder(cx);
    let on_screen = f.members[0].clone();
    f.browser.activate_tab(cx, &on_screen);
    f.browser.sleep_tabs(cx, f.members[1..].to_vec());
    f.press_minus(cx);
    assert!(f.collapsed(), "the first press folds the folder");
    assert_eq!(f.open_members(), vec![on_screen.clone()]);
    assert_eq!(f.browser.active(), on_screen);
    assert!(f.shows_row(cx, &on_screen));
    assert!(!f.shows_row(cx, &f.members[1]));
    f.press_minus(cx);
    assert!(
        f.open_members().is_empty(),
        "the second press unloads the tab on screen"
    );
    assert!(f.collapsed());
    assert!(!f.members.contains(&f.browser.active()));
    assert!(!f.shows_row(cx, &on_screen));
}

#[gpui::test]
fn the_top_strip_minus_folds_then_unloads_the_tab_on_screen_once_reopened(cx: &mut TestAppContext) {
    let f = pinned_folder(cx);
    let on_screen = f.members[0].clone();
    f.top_strip_on(cx, on_screen.clone());
    f.press_strip_minus(cx);
    assert!(f.collapsed(), "the first press folds the group");
    assert_eq!(f.open_members(), vec![on_screen.clone()]);
    assert_eq!(f.browser.active(), on_screen);
    f.fold(cx, false);
    f.press_strip_minus(cx);
    assert!(
        f.open_members().is_empty(),
        "a press on the reopened group unloads the tab on screen"
    );
    assert!(f.collapsed());
    assert!(!f.members.contains(&f.browser.active()));
}

#[gpui::test]
fn a_reopened_top_strip_group_comes_to_rest_on_the_stepped_clock_before_its_minus_is_pressed(
    cx: &mut TestAppContext,
) {
    let f = pinned_folder(cx);
    f.top_strip_on(cx, f.members[0].clone());
    assert!(
        !f.browser.strip_moving(),
        "stepping the clock brings the strip to rest after switching to top tabs"
    );
    f.fold(cx, true);
    f.browser.settle_strip(cx);
    f.fold(cx, false);
    motion_clock::advance(FRAME);
    f.browser.redraw(cx);
    assert!(f.browser.strip_moving(), "reopening the group glides");
    let aimed_mid_glide = f.browser.bounds(cx, "strip-group-close");
    motion_clock::advance(FRAME);
    f.browser.redraw(cx);
    assert_ne!(
        f.browser.bounds(cx, "strip-group-close"),
        aimed_mid_glide,
        "a minus aimed mid-glide moves before a late press lands"
    );
    f.browser.settle_strip(cx);
    assert!(
        !f.browser.strip_moving(),
        "stepping the clock brings the reopened group to rest"
    );
    let aimed = f.browser.drawn(cx, "strip-group-close");
    motion_clock::advance(crate::sidebar::strip_motion::TOGGLE * 10);
    f.browser.redraw(cx);
    assert_eq!(
        f.browser.bounds(cx, "strip-group-close"),
        Some(aimed),
        "a settled minus stays under the pointer however long the machine stalls"
    );
    f.browser.click_at(cx, aimed.center());
    assert!(
        f.collapsed(),
        "the press lands on the minus and folds the group"
    );
    assert_eq!(f.open_members(), vec![f.members[0].clone()]);
}
