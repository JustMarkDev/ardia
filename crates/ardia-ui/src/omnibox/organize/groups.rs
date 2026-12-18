use ardia_state::actions::GroupPatch;
use ardia_state::groups::{TabGroup, ancestors};
use ardia_state::omnibox::suggest::{CommandAction, SuggestOptions, matching_groups};
use ardia_state::windows::BrowserWindow;
use ardia_state::{Action, BrowserState, TabId};

use crate::sidebar::{drag_motion, scroll_edge, selected_pill};
use crate::window::browser_window::BrowserWindowView;

const OPEN: &str = "openGroup:";
const ADD: &str = "addToGroup:";

fn visible(window: &BrowserWindow, group: &TabGroup) -> bool {
    window.kind.shows_sidebar()
        && group.window_id == window.id
        && group.profile_id == window.profile_id
        && !group.name.trim().is_empty()
}

fn movable(state: &BrowserState, group: &TabGroup) -> Option<TabId> {
    let tab = state.active_tab(group.window_id.as_str())?;
    (tab.profile_id == group.profile_id
        && !tab.live.peek
        && !ardia_state::tabs::is_new_tab_url(&tab.url)
        && !group.tab_ids.contains(&tab.id))
    .then(|| tab.id.clone())
}

#[derive(Default)]
pub(in crate::omnibox) struct GroupActions {
    pub exact_opens: Vec<CommandAction>,
    pub other: Vec<CommandAction>,
}

impl GroupActions {
    pub(in crate::omnibox) fn apply_to<'a>(&'a self, options: &mut SuggestOptions<'a>) {
        options.exact_group_opens = &self.exact_opens;
        options.group_actions = &self.other;
    }
}

pub(in crate::omnibox) fn actions(state: &BrowserState, window: &str, query: &str) -> GroupActions {
    let Some(window) = state.window(window) else {
        return GroupActions::default();
    };
    let groups = state
        .groups
        .values()
        .filter(|g| visible(window, g))
        .map(AsRef::as_ref);
    let matches = matching_groups(query, groups, |g: &TabGroup| {
        let parent = g
            .parent_id
            .as_ref()
            .and_then(|id| state.groups.get(id))
            .filter(|parent| visible(window, parent))
            .map(|parent| parent.name.as_str());
        (g.id.as_str(), g.name.as_str(), parent)
    });
    let mut rows = GroupActions::default();
    for hit in matches {
        let group = hit.group;
        let row = |prefix: &str, template: &str, icon: &str| CommandAction {
            id: format!("{prefix}{}", group.id),
            title: crate::i18n::fill(template, &[("name", group.name.trim())]),
            keywords: Vec::new(),
            hint: hit.parent.map(str::to_owned),
            icon: Some(icon.to_owned()),
        };
        let open = row(OPEN, crate::i18n::t("Open {name}"), "folder");
        if hit.exact {
            rows.exact_opens.push(open);
        } else {
            rows.other.push(open);
        }
        if movable(state, group).is_some() {
            rows.other.push(if group.pinned {
                row(ADD, crate::i18n::t("Pin to {name}"), "pin")
            } else {
                row(ADD, crate::i18n::t("Add to {name}"), "plus")
            });
        }
    }
    rows
}

pub(in crate::omnibox) fn run(state: &BrowserState, window: &str, id: &str) -> Option<Pick> {
    let target = id.strip_prefix(OPEN).or_else(|| id.strip_prefix(ADD))?;
    let window = state.window(window)?;
    let group = state.group(target).filter(|g| visible(window, g))?;
    let mut actions = Vec::new();
    if id.starts_with(ADD) {
        let tab = movable(state, group)?;
        actions.push(Action::DropIntoGroup {
            group: group.id.clone(),
            tabs: vec![tab],
        });
    }
    for id in ancestors(&state.groups, target)
        .into_iter()
        .rev()
        .chain([group.id.clone()])
    {
        if state.groups[&id].collapsed {
            actions.push(Action::UpdateGroup {
                group: id,
                patch: GroupPatch {
                    collapsed: Some(false),
                    ..Default::default()
                },
            });
        }
    }
    if id.starts_with(OPEN)
        && let Some(tab) = group
            .tab_ids
            .iter()
            .filter_map(|id| state.tabs.get(id))
            .max_by_key(|tab| (Some(&tab.id) == window.active_tab(), tab.last_active_at))
    {
        actions.push(Action::ActivateTab {
            tab: tab.id.clone(),
        });
    }
    Some(Pick {
        actions,
        row: drag_motion::group_row_key(&group.id),
        page: format!("{}:{}", window.id, window.profile_id),
    })
}

pub(in crate::omnibox) struct Pick {
    actions: Vec<Action>,
    row: TabId,
    page: String,
}

impl Pick {
    pub(in crate::omnibox) fn apply(
        self,
        view: &mut BrowserWindowView,
        window: &mut gpui::Window,
        cx: &mut gpui::Context<BrowserWindowView>,
    ) {
        for action in self.actions {
            view.dispatch(action, window, cx);
        }
        let id = view.window_id.clone();
        window.on_next_frame(move |window, _| {
            window.on_next_frame(move |window, _| {
                let scroll = scroll_edge::handle(&self.page);
                selected_pill::reveal(&scroll, id.as_str(), &self.row);
                window.refresh();
            });
        });
    }
}
