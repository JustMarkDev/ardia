use std::collections::HashMap;

use crate::groups::{self, GroupColor};
use crate::ids::{ContainerId, GroupId, ProfileId, SplitId, TabId, WindowId};
use crate::model::{Orientation, TabPin};
use crate::splits::SplitSlot;
use crate::state::BrowserState;

pub const MAX_LAYOUT_TABS: usize = 500;
pub const MAX_LAYOUT_GROUPS: usize = 256;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LayoutPin {
    Tile,
    Row,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct LayoutTab {
    pub id: Option<TabId>,
    pub pin_key: Option<String>,
    pub url: String,
    pub title: String,
    pub custom_title: Option<String>,
    pub favicon: Option<String>,
    pub profile: Option<ProfileId>,
    pub container: Option<ContainerId>,
    pub pin: Option<LayoutPin>,
    pub pinned_url: Option<String>,
    pub muted: bool,
    pub group: Option<usize>,
    pub folder: Option<usize>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct LayoutGroup {
    pub id: Option<GroupId>,
    pub name: String,
    pub icon: Option<String>,
    pub color: Option<GroupColor>,
    pub collapsed: bool,
    pub pinned: bool,
    pub parent: Option<usize>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct LayoutFolder {
    pub id: Option<String>,
    pub name: String,
}

#[derive(Clone, Debug, PartialEq)]
pub enum LayoutSlot {
    Pane {
        size: f64,
        tab: usize,
    },
    Stack {
        size: f64,
        stack: [usize; 2],
        stack_sizes: [f64; 2],
    },
}

impl LayoutSlot {
    pub fn tabs(&self) -> Vec<usize> {
        match self {
            LayoutSlot::Pane { tab, .. } => vec![*tab],
            LayoutSlot::Stack { stack, .. } => stack.to_vec(),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct LayoutSplit {
    pub id: Option<SplitId>,
    pub orientation: Orientation,
    pub slots: Vec<LayoutSlot>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct SavedLayout {
    pub window: Option<WindowId>,
    pub profile: Option<ProfileId>,
    pub tabs: Vec<LayoutTab>,
    pub groups: Vec<LayoutGroup>,
    pub folders: Vec<LayoutFolder>,
    pub splits: Vec<LayoutSplit>,
    pub active: Option<usize>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct RestoredLayout {
    pub tabs: Vec<TabId>,
    pub groups: Vec<Option<GroupId>>,
}

impl SavedLayout {
    pub fn of(
        state: &BrowserState,
        window: &WindowId,
        profile: Option<&ProfileId>,
    ) -> Option<SavedLayout> {
        let w = state.window(window.as_str())?;
        let profile = profile.unwrap_or(&w.profile_id).clone();
        let listed: Vec<_> = w
            .tab_ids
            .iter()
            .filter_map(|id| state.tabs.get(id))
            .filter(|t| t.profile_id == profile && !t.live.peek)
            .collect();
        let at: HashMap<&TabId, usize> =
            listed.iter().enumerate().map(|(i, t)| (&t.id, i)).collect();
        let mut owned: Vec<(usize, usize, &GroupId)> = state
            .groups
            .values()
            .filter(|g| g.window_id == *window && g.profile_id == profile)
            .filter_map(|g| {
                g.tab_ids
                    .iter()
                    .filter_map(|t| at.get(t).copied())
                    .min()
                    .map(|first| {
                        let depth = groups::ancestors(&state.groups, g.id.as_str()).len();
                        (first, depth, &g.id)
                    })
            })
            .collect();
        owned.sort();
        let group_at: HashMap<&GroupId, usize> = owned
            .iter()
            .enumerate()
            .map(|(i, (_, _, id))| (*id, i))
            .collect();
        let groups = owned
            .iter()
            .map(|(_, _, id)| {
                let g = &state.groups[*id];
                LayoutGroup {
                    id: Some(g.id.clone()),
                    name: g.name.clone(),
                    icon: g.icon.clone(),
                    color: g.color,
                    collapsed: g.collapsed,
                    pinned: g.pinned,
                    parent: g.parent_id.as_ref().and_then(|p| group_at.get(p).copied()),
                }
            })
            .collect();
        let index = groups::group_index(&state.groups);
        let mut folders: Vec<LayoutFolder> = Vec::new();
        let tabs = listed
            .iter()
            .map(|t| {
                let folder = match &t.pin {
                    Some(TabPin::Tile {
                        folder: Some(folder),
                    }) => Some(
                        folders
                            .iter()
                            .position(|f| f.id.as_deref() == Some(folder.id.as_str()))
                            .unwrap_or_else(|| {
                                folders.push(LayoutFolder {
                                    id: Some(folder.id.clone()),
                                    name: folder.name.clone(),
                                });
                                folders.len() - 1
                            }),
                    ),
                    _ => None,
                };
                LayoutTab {
                    id: Some(t.id.clone()),
                    pin_key: state
                        .in_pinned_container(t.id.as_str())
                        .then(|| t.pin_key().to_owned()),
                    url: t.saved_url().to_owned(),
                    title: t.title.clone(),
                    custom_title: t.custom_title.clone(),
                    favicon: t.favicon.clone(),
                    profile: Some(t.profile_id.clone()),
                    container: t.container_id.clone(),
                    pin: t.pin.as_ref().map(|pin| match pin {
                        TabPin::Tile { .. } => LayoutPin::Tile,
                        TabPin::Row => LayoutPin::Row,
                    }),
                    pinned_url: t.pinned_url.clone(),
                    muted: t.muted,
                    group: index
                        .innermost
                        .get(&t.id)
                        .and_then(|g| group_at.get(g).copied()),
                    folder,
                }
            })
            .collect();
        let splits = state
            .splits
            .values()
            .filter(|s| s.window_id == *window)
            .filter_map(|s| {
                let slots: Option<Vec<LayoutSlot>> = s
                    .slots
                    .iter()
                    .map(|slot| match slot {
                        SplitSlot::Pane { size, tab_id } => Some(LayoutSlot::Pane {
                            size: *size,
                            tab: *at.get(tab_id)?,
                        }),
                        SplitSlot::Stack {
                            size,
                            stack,
                            stack_sizes,
                        } => Some(LayoutSlot::Stack {
                            size: *size,
                            stack: [*at.get(&stack[0])?, *at.get(&stack[1])?],
                            stack_sizes: *stack_sizes,
                        }),
                    })
                    .collect();
                Some(LayoutSplit {
                    id: Some(s.id.clone()),
                    orientation: s.orientation,
                    slots: slots?,
                })
            })
            .collect();
        Some(SavedLayout {
            window: Some(window.clone()),
            active: w
                .active_tab_ids
                .get(&profile)
                .and_then(|id| at.get(id).copied()),
            profile: Some(profile),
            tabs,
            groups,
            folders,
            splits,
        })
    }
}
