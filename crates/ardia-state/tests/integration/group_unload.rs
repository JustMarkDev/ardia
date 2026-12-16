use crate::common::{World, check_invariants};
use ardia_state::actions::Action;
use ardia_state::group_unload::{Minus, unload_group};
use ardia_state::{GroupId, TabId, WindowId};

struct Folder {
    w: World,
    win: WindowId,
    outside: TabId,
    members: Vec<TabId>,
    group: GroupId,
}

fn pinned_folder() -> Folder {
    let mut w = World::new();
    let win = w.open();
    let outside = w.open_tab(&win, "https://outside.example/");
    let members: Vec<TabId> = ["a", "b", "c"]
        .iter()
        .map(|name| w.open_tab(&win, &format!("https://{name}.example/")))
        .collect();
    let group = w
        .act(Action::GroupTabs {
            tabs: members.clone(),
            name: "Browsers".into(),
            pinned: true,
        })
        .group
        .expect("a group");
    Folder {
        w,
        win,
        outside,
        members,
        group,
    }
}

impl Folder {
    fn press(&mut self) {
        for action in unload_group(&self.w.state, &self.group, Minus::ShownWhenFolded) {
            self.w.act(action);
        }
        check_invariants(&self.w.state);
    }

    fn activate(&mut self, tab: &TabId) {
        self.w.act(Action::ActivateTab { tab: tab.clone() });
    }

    fn open_members(&self) -> Vec<TabId> {
        self.members
            .iter()
            .filter(|t| self.w.state.tabs[*t].page.has_page())
            .cloned()
            .collect()
    }

    fn collapsed(&self) -> bool {
        self.w.state.groups[&self.group].collapsed
    }
}

#[test]
fn one_press_unloads_and_folds_a_folder_that_is_not_on_screen() {
    let mut f = pinned_folder();
    let outside = f.outside.clone();
    f.activate(&outside);
    assert_eq!(f.open_members(), f.members);
    f.press();
    assert!(f.open_members().is_empty());
    assert!(f.collapsed());
    assert_eq!(f.w.active(&f.win), outside);
}

#[test]
fn the_first_press_keeps_the_tab_on_screen_and_the_second_unloads_it() {
    let mut f = pinned_folder();
    let on_screen = f.members[1].clone();
    f.activate(&on_screen);
    f.press();
    assert_eq!(f.open_members(), vec![on_screen.clone()]);
    assert!(f.collapsed());
    assert_eq!(f.w.active(&f.win), on_screen);
    f.press();
    assert!(f.open_members().is_empty());
    assert!(f.collapsed());
    assert!(!f.members.contains(&f.w.active(&f.win)));
}

#[test]
fn an_open_folder_whose_other_tabs_already_sleep_folds_before_unloading_the_tab_on_screen() {
    let mut f = pinned_folder();
    let on_screen = f.members[0].clone();
    f.activate(&on_screen);
    f.w.act(Action::SleepTabs {
        tabs: f.members[1..].to_vec(),
    });
    assert_eq!(f.open_members(), vec![on_screen.clone()]);
    assert!(!f.collapsed());
    f.press();
    assert!(f.collapsed());
    assert_eq!(f.open_members(), vec![on_screen.clone()]);
    assert_eq!(f.w.active(&f.win), on_screen);
    f.press();
    assert!(f.open_members().is_empty());
    assert!(!f.members.contains(&f.w.active(&f.win)));
}

#[test]
fn a_folded_folder_with_tabs_still_open_behind_unloads_them_and_keeps_the_tab_on_screen() {
    let mut f = pinned_folder();
    let on_screen = f.members[0].clone();
    f.activate(&on_screen);
    f.w.act(Action::UpdateGroup {
        group: f.group.clone(),
        patch: ardia_state::GroupPatch {
            collapsed: Some(true),
            ..ardia_state::GroupPatch::default()
        },
    });
    assert_eq!(f.open_members(), f.members);
    f.press();
    assert_eq!(f.open_members(), vec![on_screen.clone()]);
    assert_eq!(f.w.active(&f.win), on_screen);
}

#[test]
fn a_split_on_screen_inside_the_folder_counts_as_one_tab_on_screen() {
    let mut f = pinned_folder();
    let (left, right) = (f.members[0].clone(), f.members[1].clone());
    f.w.act(Action::SplitTabs {
        tabs: vec![left.clone(), right.clone()],
        orientation: ardia_state::model::Orientation::Horizontal,
    });
    f.activate(&left);
    f.press();
    let mut open = f.open_members();
    open.sort();
    let mut pair = vec![left, right];
    pair.sort();
    assert_eq!(open, pair);
    assert!(f.collapsed());
    f.press();
    assert!(f.open_members().is_empty());
    assert!(!f.members.contains(&f.w.active(&f.win)));
}

fn split_with_a_top_app() -> (Folder, TabId) {
    let mut f = pinned_folder();
    let tile = f.w.open_tab(&f.win, "https://tile.example/");
    f.w.act(Action::SetPin {
        tab: tile.clone(),
        pin: Some(ardia_state::model::TabPin::TILE),
    });
    let member = f.members[0].clone();
    f.w.act(Action::SplitTabs {
        tabs: vec![member.clone(), tile.clone()],
        orientation: ardia_state::model::Orientation::Horizontal,
    });
    f.activate(&member);
    f.press();
    (f, tile)
}

fn pages(f: &Folder) -> Vec<(TabId, bool)> {
    let mut out: Vec<(TabId, bool)> =
        f.w.state
            .tabs
            .values()
            .map(|t| (t.id.clone(), t.page.has_page()))
            .collect();
    out.sort();
    out
}

#[test]
fn the_second_press_on_a_split_with_a_top_app_unloads_as_the_rows_own_minus_does() {
    let (mut folder, _) = split_with_a_top_app();
    let (mut row, _) = split_with_a_top_app();
    folder.press();
    let member = row.members[0].clone();
    row.w.act(Action::CloseTabs {
        tabs: vec![member],
        last_closes_window: false,
    });
    assert_eq!(pages(&folder), pages(&row));
    assert_eq!(folder.w.active(&folder.win), row.w.active(&row.win));
    check_invariants(&folder.w.state);
    folder.press();
    assert!(folder.open_members().is_empty());
}

#[test]
fn a_minus_hidden_on_a_folded_group_unloads_the_tab_on_screen_when_nothing_else_is_open() {
    let mut f = pinned_folder();
    let on_screen = f.members[0].clone();
    f.activate(&on_screen);
    f.w.act(Action::SleepTabs {
        tabs: f.members[1..].to_vec(),
    });
    for action in unload_group(&f.w.state, &f.group, Minus::HiddenWhenFolded) {
        f.w.act(action);
    }
    check_invariants(&f.w.state);
    assert!(f.open_members().is_empty());
    assert!(f.collapsed());
    assert!(!f.members.contains(&f.w.active(&f.win)));
}

#[test]
fn the_last_press_in_a_window_holding_only_the_folder_wakes_no_member() {
    for after in ["previouslyActive", "tabAbove", "tabBelow"] {
        let mut f = pinned_folder();
        f.w.act(Action::UpdateSettings {
            patch: ardia_state::settings::SettingsPatch::new().set("afterClosingTab", after),
            from_sync: false,
        });
        let on_screen = f.members[0].clone();
        f.activate(&on_screen);
        let others: Vec<TabId> =
            f.w.order(&f.win)
                .into_iter()
                .filter(|t| !f.members.contains(t))
                .collect();
        f.w.act(Action::CloseTabs {
            tabs: others,
            last_closes_window: false,
        });
        f.w.act(Action::SleepTabs {
            tabs: f.members[1..].to_vec(),
        });
        f.press();
        f.press();
        assert!(f.open_members().is_empty(), "afterClosingTab {after}");
        assert!(
            !f.members.contains(&f.w.active(&f.win)),
            "afterClosingTab {after}"
        );
    }
}
