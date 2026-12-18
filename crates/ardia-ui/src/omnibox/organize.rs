pub(super) mod groups;

use ardia_state::actions::Action;
use ardia_state::model::Orientation;
use ardia_state::omnibox::suggest::CommandAction;
use ardia_state::splits::{MAX_SPLIT_PANES, SplitSide, SplitView};
use ardia_state::tabs::Tab;
use ardia_state::windows::WindowKind;
use ardia_state::{BrowserState, ProfileId, TabId};

use crate::msg::Msg;
use crate::popovers::context_menu::{MenuEntry, MenuItem};

pub const MOVE_TAB_TO_PROFILE: &str = "moveTabToProfile:";
pub const MOVE_TAB_TO_NEW_PROFILE: &str = "moveTabToProfile:new";
pub const MOVE_TO_PROFILE_ICON: &str = "arrow.right.circle";
pub const MOVE_TO_NEW_PROFILE_ICON: &str = "person.crop.circle.badge.plus";

pub struct Context<'a> {
    pub state: &'a BrowserState,
    pub window: &'a str,
    pub tab: &'a Tab,
    pub split: Option<&'a SplitView>,
}

pub enum Run {
    Msgs(Vec<Msg>),
    Menu(Vec<MenuEntry>),
}

struct Def {
    id: &'static str,
    title: fn(&Context) -> String,
    icon: &'static str,
    keywords: &'static [&'static str],
    shows: fn(&Context) -> bool,
}

pub fn side_by_side(split: Option<&SplitView>) -> bool {
    split.is_some_and(|s| s.orientation == Orientation::Horizontal)
}

fn has_room(split: Option<&SplitView>) -> bool {
    split.is_none_or(|s| s.tab_ids().len() < MAX_SPLIT_PANES)
}

fn stacked(c: &Context) -> bool {
    c.split.is_some_and(|s| s.is_stacked(c.tab.id.as_str()))
}

fn in_profiles(c: &Context) -> bool {
    c.state
        .window(c.window)
        .is_some_and(|w| w.kind != WindowKind::Incognito)
        && !c.tab.profile_id.is_incognito()
}

pub fn split_candidates<'a>(c: &Context<'a>) -> Vec<&'a Tab> {
    let members: Vec<TabId> = c.split.map(|s| s.tab_ids()).unwrap_or_default();
    c.state
        .view_tabs(c.window, None)
        .into_iter()
        .map(AsRef::as_ref)
        .filter(|t| t.id != c.tab.id && !t.url.is_empty() && !members.contains(&t.id))
        .collect()
}

const DEFS: &[Def] = &[
    Def {
        id: "split:sideBySide",
        icon: "rectangle.split.2x1",
        title: |_| "Split View Side by Side".into(),
        keywords: &["split view", "side by side", "new split", "vertical split"],
        shows: |c| c.split.is_none(),
    },
    Def {
        id: "split:stacked",
        icon: "rectangle.split.1x2",
        title: |_| "Split View Stacked".into(),
        keywords: &[
            "split view",
            "stacked",
            "top and bottom",
            "horizontal split",
        ],
        shows: |c| c.split.is_none(),
    },
    Def {
        id: "split:withTab",
        icon: "plus.rectangle.on.rectangle",
        title: |c| {
            if c.split.is_some() {
                "Add Tab to Split View…".into()
            } else {
                "Split View with Tab…".into()
            }
        },
        keywords: &[
            "split view",
            "add tab to split",
            "split with tab",
            "add pane",
        ],
        shows: |c| has_room(c.split) && !split_candidates(c).is_empty(),
    },
    Def {
        id: "split:add",
        icon: "rectangle.split.3x1",
        title: |c| {
            if side_by_side(c.split) {
                "Add Vertical Split View".into()
            } else {
                "Add Horizontal Split View".into()
            }
        },
        keywords: &["split view", "add pane", "new pane"],
        shows: |c| c.split.is_some() && has_room(c.split),
    },
    Def {
        id: "split:cross",
        icon: "rectangle.bottomhalf.inset.filled",
        title: |c| {
            if side_by_side(c.split) {
                "Add Bottom Split".into()
            } else {
                "Add Right Split".into()
            }
        },
        keywords: &["split view", "add pane", "stacked", "side by side"],
        shows: |c| c.split.is_some() && has_room(c.split) && !stacked(c),
    },
    Def {
        id: "split:flip",
        icon: "arrow.left.arrow.right",
        title: |_| "Flip Split View".into(),
        keywords: &["split view", "swap panes"],
        shows: |c| c.split.is_some(),
    },
    Def {
        id: "split:convert",
        icon: "rectangle.split.1x2",
        title: |c| {
            if side_by_side(c.split) {
                "Convert to Vertical Split View".into()
            } else {
                "Convert to Horizontal Split View".into()
            }
        },
        keywords: &["split view", "rotate split", "stacked", "side by side"],
        shows: |c| c.split.is_some(),
    },
    Def {
        id: "split:remove",
        icon: "rectangle.portrait.and.arrow.right",
        title: |_| "Remove from Split View".into(),
        keywords: &["split view", "remove pane", "unsplit tab"],
        shows: |c| c.split.is_some(),
    },
    Def {
        id: "split:exit",
        icon: "rectangle.split.3x1",
        title: |_| "Exit Split View".into(),
        keywords: &[
            "split view",
            "separate all tabs",
            "unsplit",
            "close split view",
            "end split",
        ],
        shows: |c| c.split.is_some(),
    },
    Def {
        id: "profile:moveTab",
        icon: "person.crop.circle",
        title: |_| "Move Tab to Profile…".into(),
        keywords: &[
            "move tab",
            "move to profile",
            "move to space",
            "send tab to profile",
        ],
        shows: in_profiles,
    },
    Def {
        id: "profile:rename",
        icon: "pencil",
        title: |_| "Rename Profile…".into(),
        keywords: &["rename profile", "rename space", "profile name"],
        shows: in_profiles,
    },
    Def {
        id: "profile:edit",
        icon: "person.2",
        title: |_| "Edit Profiles…".into(),
        keywords: &[
            "manage profiles",
            "reorder profiles",
            "delete profile",
            "spaces",
            "profile settings",
        ],
        shows: in_profiles,
    },
];

pub fn is_organize_id(id: &str) -> bool {
    DEFS.iter().any(|d| d.id == id) || id.starts_with(MOVE_TAB_TO_PROFILE)
}

pub fn context_for<'a>(state: &'a BrowserState, window: &'a str) -> Option<Context<'a>> {
    let w = state.window(window)?;
    if w.kind == WindowKind::LittleArdia {
        return None;
    }
    let tab = state.active_tab(window)?;
    if state.hidden_empty_card(tab) {
        return None;
    }
    Some(Context {
        state,
        window,
        tab: tab.as_ref(),
        split: state.split_of(tab.id.as_str()).map(AsRef::as_ref),
    })
}

fn words(list: &[&str]) -> Vec<String> {
    list.iter().map(|k| (*k).to_owned()).collect()
}

fn profile_name(state: &BrowserState, id: &ProfileId) -> String {
    state
        .profiles
        .get(id)
        .map(|p| p.name.clone())
        .unwrap_or_default()
}

pub fn organize_actions(state: &BrowserState, window: Option<&str>) -> Vec<CommandAction> {
    let Some(c) = window.and_then(|w| context_for(state, w)) else {
        return Vec::new();
    };
    let mut out: Vec<CommandAction> = DEFS
        .iter()
        .filter(|d| (d.shows)(&c))
        .map(|d| CommandAction {
            id: d.id.to_owned(),
            title: (d.title)(&c),
            keywords: words(d.keywords),
            hint: None,
            icon: Some(d.icon.to_owned()),
        })
        .collect();
    if in_profiles(&c) {
        for id in state.profile_order.iter() {
            if *id == c.tab.profile_id {
                continue;
            }
            let name = profile_name(state, id);
            out.push(CommandAction {
                id: format!("{MOVE_TAB_TO_PROFILE}{id}"),
                title: format!("Move Tab to {name}"),
                keywords: vec![
                    name,
                    "move tab".into(),
                    "move to profile".into(),
                    "move to space".into(),
                ],
                hint: None,
                icon: Some(MOVE_TO_PROFILE_ICON.to_owned()),
            });
        }
        out.push(CommandAction {
            id: MOVE_TAB_TO_NEW_PROFILE.to_owned(),
            title: "Move Tab to New Profile".into(),
            keywords: words(&["move tab", "new profile", "new space"]),
            hint: None,
            icon: Some(MOVE_TO_NEW_PROFILE_ICON.to_owned()),
        });
    }
    out
}

fn new_pane(c: &Context, side: SplitSide) -> Run {
    Run::Msgs(vec![Msg::Store(Action::OpenSplitPane {
        window: ardia_state::WindowId::new(c.window),
        side,
        url: None,
    })])
}

fn move_to(tab: &TabId, profile: &ProfileId) -> Msg {
    Msg::Store(Action::MoveTabsToProfile {
        tabs: vec![tab.clone()],
        profile: profile.clone(),
        before: None,
        background: false,
    })
}

fn move_tab_to_profile(state: &BrowserState, window: &str, target: &str) -> Option<Vec<Msg>> {
    let w = state.window(window)?;
    if matches!(w.kind, WindowKind::LittleArdia | WindowKind::Incognito) {
        return None;
    }
    let tab = state.active_tab(window)?;
    if tab.profile_id.is_incognito() {
        return None;
    }
    if target == "new" {
        return Some(vec![Msg::People(
            crate::profiles::layer::PeopleMsg::CreateProfileMovingTabs(vec![tab.id.clone()]),
        )]);
    }
    let profile = ProfileId::new(target);
    (profile != tab.profile_id && state.profiles.contains_key(&profile))
        .then(|| vec![move_to(&tab.id, &profile)])
}

pub(super) fn run_command(
    view: &mut crate::window::browser_window::BrowserWindowView,
    id: &str,
    window: &mut gpui::Window,
    cx: &mut gpui::Context<crate::window::browser_window::BrowserWindowView>,
) {
    if let Some(pick) = groups::run(&view.state, view.window_id.as_str(), id) {
        pick.apply(view, window, cx);
    } else {
        view.run_command(id, window, cx);
    }
}

pub fn run(state: &BrowserState, window: &str, id: &str) -> Option<Run> {
    if !is_organize_id(id) {
        return None;
    }
    if let Some(target) = id.strip_prefix(MOVE_TAB_TO_PROFILE) {
        return Some(Run::Msgs(
            move_tab_to_profile(state, window, target).unwrap_or_default(),
        ));
    }
    let Some(c) = context_for(state, window) else {
        return Some(Run::Msgs(Vec::new()));
    };
    let def = DEFS.iter().find(|d| d.id == id)?;
    if !(def.shows)(&c) {
        return Some(Run::Msgs(Vec::new()));
    }
    let split = c.split;
    let store = |action: Action| Run::Msgs(vec![Msg::Store(action)]);
    Some(match id {
        "split:sideBySide" => new_pane(&c, SplitSide::Right),
        "split:stacked" => new_pane(&c, SplitSide::Bottom),
        "split:add" => new_pane(
            &c,
            if side_by_side(split) {
                SplitSide::Right
            } else {
                SplitSide::Bottom
            },
        ),
        "split:cross" => new_pane(
            &c,
            if side_by_side(split) {
                SplitSide::Bottom
            } else {
                SplitSide::Right
            },
        ),
        "split:withTab" => {
            let side = if split.is_some() && !side_by_side(split) {
                SplitSide::Bottom
            } else {
                SplitSide::Right
            };
            Run::Menu(
                split_candidates(&c)
                    .into_iter()
                    .map(|t| {
                        MenuItem::new(
                            format!("splitWith:{}", t.id),
                            crate::window::chrome::tab_title(t),
                        )
                        .msg(Msg::Store(Action::DropIntoSplit {
                            tab: t.id.clone(),
                            anchor: c.tab.id.clone(),
                            side,
                        }))
                        .entry()
                    })
                    .collect(),
            )
        }
        "split:flip" => store(Action::ReverseSplit {
            split: split?.id.clone(),
        }),
        "split:convert" => store(Action::FlipSplit {
            split: split?.id.clone(),
        }),
        "split:remove" => store(Action::RemoveFromSplit {
            tab: c.tab.id.clone(),
        }),
        "split:exit" => store(Action::Unsplit {
            split: split?.id.clone(),
        }),
        "profile:moveTab" => Run::Menu(
            crate::primitives::pop_up_menu::profile_menu_rows(state)
                .map(|row| {
                    let id = row.id;
                    let here = *id == c.tab.profile_id;
                    MenuItem::profile(format!("moveTo:{id}"), &row)
                        .checked(here)
                        .enabled(!here)
                        .msg(move_to(&c.tab.id, id))
                        .entry()
                })
                .collect(),
        ),
        "profile:rename" => Run::Msgs(
            state
                .window(window)
                .map(|w| {
                    vec![Msg::People(crate::profiles::layer::PeopleMsg::Rename(
                        w.profile_id.clone(),
                    ))]
                })
                .unwrap_or_default(),
        ),
        "profile:edit" => Run::Msgs(
            state
                .window(window)
                .map(|w| {
                    vec![Msg::SettingsTo(
                        crate::settings::SettingsDestination::profile(w.profile_id.clone()),
                    )]
                })
                .unwrap_or_default(),
        ),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use ardia_state::ids::IdGen;
    use ardia_state::persistence::session::{LoadOptions, SessionData};
    use ardia_state::windows::WindowKind;

    fn world() -> (BrowserState, IdGen, String) {
        let ids = IdGen::new(1);
        let mut s = BrowserState::from_session(SessionData::fresh(LoadOptions::default()), 1);
        s.apply(
            Action::OpenWindow {
                kind: WindowKind::Main,
                profile: None,
                url: Some("https://a.example/".into()),
                frame: None,
            },
            2,
            &ids,
        )
        .expect("window");
        let window = s.window_order.last().expect("a window").to_string();
        (s, ids, window)
    }

    fn ids_of(s: &BrowserState, window: &str) -> Vec<String> {
        organize_actions(s, Some(window))
            .into_iter()
            .map(|a| a.id)
            .collect()
    }

    #[test]
    fn a_lone_page_offers_new_splits_and_profile_rows() {
        let (s, _, window) = world();
        let ids = ids_of(&s, &window);
        assert_eq!(
            ids,
            [
                "split:sideBySide",
                "split:stacked",
                "profile:moveTab",
                "profile:rename",
                "profile:edit",
                "moveTabToProfile:new",
            ]
        );
        let titles: Vec<String> = organize_actions(&s, Some(&window))
            .into_iter()
            .map(|a| a.title)
            .collect();
        assert_eq!(titles[0], "Split View Side by Side");
        assert_eq!(titles[5], "Move Tab to New Profile");
    }

    #[test]
    fn a_split_offers_the_split_rows_with_the_old_titles() {
        let (mut s, ids, window) = world();
        s.apply(
            Action::OpenSplitPane {
                window: ardia_state::WindowId::new(&window),
                side: SplitSide::Right,
                url: Some("https://b.example/".into()),
            },
            3,
            &ids,
        )
        .expect("split");
        let rows = organize_actions(&s, Some(&window));
        let titles: Vec<&str> = rows.iter().map(|a| a.title.as_str()).collect();
        assert!(titles.contains(&"Add Vertical Split View"));
        assert!(titles.contains(&"Add Bottom Split"));
        assert!(titles.contains(&"Flip Split View"));
        assert!(titles.contains(&"Convert to Vertical Split View"));
        assert!(titles.contains(&"Exit Split View"));
        assert!(!titles.contains(&"Split View Side by Side"));
        let Some(Run::Msgs(msgs)) = run(&s, &window, "split:exit") else {
            panic!("exit runs");
        };
        assert!(matches!(
            msgs.as_slice(),
            [Msg::Store(Action::Unsplit { .. })]
        ));
        let Some(Run::Msgs(msgs)) = run(&s, &window, "split:flip") else {
            panic!("flip runs");
        };
        assert!(matches!(
            msgs.as_slice(),
            [Msg::Store(Action::ReverseSplit { .. })]
        ));
    }

    #[test]
    fn an_empty_card_offers_no_organize_rows() {
        let (mut s, ids, window) = world();
        s.apply(
            Action::NewTab {
                window: ardia_state::WindowId::new(&window),
                tab: ardia_state::actions::NewTab::default(),
            },
            3,
            &ids,
        )
        .expect("tab");
        s.apply(
            Action::UpdateSettings {
                patch: ardia_state::settings::SettingsPatch::new().set("newTabOpens", "commandBar"),
                from_sync: false,
            },
            4,
            &ids,
        )
        .expect("settings");
        assert!(ids_of(&s, &window).is_empty());
        assert!(matches!(run(&s, &window, "split:sideBySide"), Some(Run::Msgs(m)) if m.is_empty()));
    }

    #[test]
    fn every_organize_row_carries_the_old_symbol() {
        let (mut s, ids, window) = world();
        s.apply(
            Action::CreateProfile {
                name: "Work".into(),
                color: None,
                icon: None,
            },
            3,
            &ids,
        )
        .expect("profile");
        let rows = organize_actions(&s, Some(&window));
        let icon = |id: &str| {
            rows.iter()
                .find(|a| a.id == id)
                .and_then(|a| a.icon.clone())
                .unwrap_or_default()
        };
        assert_eq!(icon("split:sideBySide"), "rectangle.split.2x1");
        assert_eq!(icon("split:stacked"), "rectangle.split.1x2");
        assert_eq!(icon("profile:moveTab"), "person.crop.circle");
        assert_eq!(icon("profile:rename"), "pencil");
        assert_eq!(icon("profile:edit"), "person.2");
        assert_eq!(
            icon(MOVE_TAB_TO_NEW_PROFILE),
            "person.crop.circle.badge.plus"
        );
        let work = rows
            .iter()
            .find(|a| a.title == "Move Tab to Work")
            .expect("a move row");
        assert_eq!(work.icon.as_deref(), Some("arrow.right.circle"));
        assert!(rows.iter().all(|a| a.icon.is_some()));
    }

    #[test]
    fn moving_to_a_new_profile_creates_it_with_the_tab_in_hand() {
        let (s, _, window) = world();
        let tab = s.active_tab(&window).expect("a tab").id.clone();
        let Some(Run::Msgs(msgs)) = run(&s, &window, MOVE_TAB_TO_NEW_PROFILE) else {
            panic!("runs");
        };
        assert!(matches!(
            msgs.as_slice(),
            [Msg::People(crate::profiles::layer::PeopleMsg::CreateProfileMovingTabs(tabs))] if tabs == &vec![tab]
        ));
    }

    #[test]
    fn the_typed_move_command_moves_the_active_tab_like_the_old_command() {
        let (mut s, ids, window) = world();
        s.apply(
            Action::CreateProfile {
                name: "Work".into(),
                color: None,
                icon: None,
            },
            3,
            &ids,
        )
        .expect("profile");
        let work = s
            .profile_order
            .iter()
            .find(|id| s.profiles.get(*id).is_some_and(|p| p.name == "Work"))
            .cloned()
            .expect("work");
        let tab = s.active_tab(&window).expect("a tab").id.clone();
        let id = format!("{MOVE_TAB_TO_PROFILE}{work}");
        let Some(Run::Msgs(msgs)) = run(&s, &window, &id) else {
            panic!("runs");
        };
        assert!(matches!(
            msgs.as_slice(),
            [Msg::Store(Action::MoveTabsToProfile { tabs, profile, .. })] if tabs == &vec![tab] && *profile == work
        ));
        let own = format!(
            "{MOVE_TAB_TO_PROFILE}{}",
            s.active_tab(&window).expect("a tab").profile_id
        );
        assert!(matches!(run(&s, &window, &own), Some(Run::Msgs(m)) if m.is_empty()));
        assert!(
            matches!(run(&s, &window, "moveTabToProfile:missing"), Some(Run::Msgs(m)) if m.is_empty())
        );
        s.apply(
            Action::NewTab {
                window: ardia_state::WindowId::new(&window),
                tab: ardia_state::actions::NewTab::default(),
            },
            4,
            &ids,
        )
        .expect("tab");
        s.apply(
            Action::UpdateSettings {
                patch: ardia_state::settings::SettingsPatch::new().set("newTabOpens", "commandBar"),
                from_sync: false,
            },
            5,
            &ids,
        )
        .expect("settings");
        assert!(
            matches!(run(&s, &window, &id), Some(Run::Msgs(m)) if m.len() == 1),
            "the command runs on any active tab, as the old runCommand did"
        );
    }
}
