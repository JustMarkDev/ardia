#![cfg(kani)]

mod single_pane {
    pub mod collections {
        #[derive(Default)]
        pub struct HashSet<T>(Option<T>);
        impl<T: Eq> HashSet<T> {
            pub fn new() -> Self {
                Self(None)
            }
            pub fn insert(&mut self, value: T) {
                assert!(self.0.replace(value).is_none());
            }
            pub fn contains(&self, value: &T) -> bool {
                self.0.as_ref() == Some(value)
            }
        }
        impl<T: Eq> FromIterator<T> for HashSet<T> {
            fn from_iter<I: IntoIterator<Item = T>>(items: I) -> Self {
                let mut set = Self::new();
                for item in items {
                    set.insert(item);
                }
                set
            }
        }
    }
}

mod group_unload {
    use crate::single_pane as std;
    include!("../src/group_unload.rs");
}

use group_unload::{Minus, unload_group};

#[derive(Clone, Copy, PartialEq, Eq, Default)]
struct Id(u8);

impl Id {
    fn as_str(&self) -> &str {
        match self.0 {
            1 => "a",
            2 => "b",
            _ => "other",
        }
    }
}

type GroupId = Id;
type TabId = Id;

#[derive(Default)]
struct GroupPatch {
    collapsed: Option<bool>,
}

enum Action {
    SleepTabs {
        tabs: Vec<TabId>,
    },
    CloseTabs {
        tabs: Vec<TabId>,
        last_closes_window: bool,
    },
    UpdateGroup {
        group: GroupId,
        patch: GroupPatch,
    },
}

mod groups {
    use super::*;
    pub struct TabGroup {
        pub window_id: Id,
        pub profile_id: Id,
        pub tab_ids: Vec<TabId>,
        pub collapsed: bool,
    }
}

mod state {
    use super::*;
    pub struct BrowserState {
        pub group: groups::TabGroup,
        pub active_tab_ids: Active,
        pub page: Page,
        pub active: bool,
        pub background: bool,
    }

    impl BrowserState {
        pub fn group(&self, _: &str) -> Option<&groups::TabGroup> {
            Some(&self.group)
        }
        pub fn window(&self, _: &str) -> Option<&Self> {
            Some(self)
        }
        pub fn split_of(&self, _: &str) -> Option<&Self> {
            None
        }
        pub fn tab_ids(&self) -> Vec<TabId> {
            vec![]
        }
        pub fn tab(&self, name: &str) -> Option<&Self> {
            match name {
                "a" if self.active => Some(self),
                "b" if self.background => Some(self),
                _ => None,
            }
        }
    }

    pub struct Active(pub Option<Id>);
    impl Active {
        pub fn get(&self, _: &Id) -> Option<&Id> {
            self.0.as_ref()
        }
    }

    pub struct Page;
    impl Page {
        pub fn has_page(&self) -> bool {
            true
        }
    }
}

#[kani::proof]
#[kani::unwind(3)]
fn unload_actions() {
    let active: bool = kani::any();
    let background: bool = kani::any();
    let collapsed: bool = kani::any();
    let hidden: bool = kani::any();
    let state = state::BrowserState {
        group: groups::TabGroup {
            window_id: Id(4),
            profile_id: Id(5),
            collapsed,
            tab_ids: vec![Id(1), Id(2)],
        },
        active_tab_ids: state::Active(Some(Id(1))),
        page: state::Page,
        active,
        background,
    };
    let minus = if hidden {
        Minus::HiddenWhenFolded
    } else {
        Minus::ShownWhenFolded
    };
    let actions = unload_group(&state, &Id(3), minus);
    let close = active && !background && (collapsed || hidden);
    assert_eq!(
        actions.len(),
        usize::from(!collapsed) + usize::from(background || close)
    );
    if background {
        assert!(matches!(&actions[0], Action::SleepTabs { tabs } if tabs.as_slice() == [Id(2)]));
    }
    if close {
        assert!(
            matches!(&actions[0], Action::CloseTabs { tabs, last_closes_window: false } if tabs.as_slice() == [Id(1)])
        );
    }
    if !collapsed {
        assert!(
            matches!(actions.last(), Some(Action::UpdateGroup { group: Id(3), patch }) if patch.collapsed == Some(true))
        );
    }
}
