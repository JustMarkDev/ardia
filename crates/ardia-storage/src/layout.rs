#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WindowList<T> {
    pub id: T,
    pub tabs: Vec<T>,
    pub active: Vec<(T, T)>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GroupList<T> {
    pub id: T,
    pub window: Option<T>,
    pub parent: Option<T>,
    pub members: Vec<T>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TabHome<T> {
    pub id: T,
    pub window: Option<T>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Layout<T> {
    pub windows: Vec<WindowList<T>>,
    pub groups: Vec<GroupList<T>>,
    pub tabs: Vec<TabHome<T>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Moved {
    Applied,
    MissingWindow,
    MissingGroup,
    MissingTab,
}

impl<T: Clone + PartialEq> Layout<T> {
    pub fn has_window(&self, id: &T) -> bool {
        self.windows.iter().any(|w| &w.id == id)
    }

    fn forget_active(&mut self, tabs: &[T], except: Option<&T>) {
        for window in &mut self.windows {
            if Some(&window.id) != except {
                window.active.retain(|(_, active)| !tabs.contains(active));
            }
        }
    }

    pub fn remove_tab(&mut self, tab: &T) {
        for window in &mut self.windows {
            window.tabs.retain(|t| t != tab);
        }
        self.forget_active(std::slice::from_ref(tab), None);
        for group in &mut self.groups {
            group.members.retain(|t| t != tab);
        }
        self.tabs.retain(|home| &home.id != tab);
    }

    pub fn move_tab(&mut self, tab: &T, dest: &T, index: usize) -> Moved {
        if !self.tabs.iter().any(|home| &home.id == tab) {
            return Moved::MissingTab;
        }
        if !self.has_window(dest) {
            return Moved::MissingWindow;
        }
        for window in &mut self.windows {
            window.tabs.retain(|t| t != tab);
        }
        self.forget_active(std::slice::from_ref(tab), Some(dest));
        if let Some(window) = self.windows.iter_mut().find(|w| &w.id == dest) {
            let at = index.min(window.tabs.len());
            window.tabs.insert(at, tab.clone());
        }
        for group in &mut self.groups {
            if group.window.as_ref() != Some(dest) {
                group.members.retain(|t| t != tab);
            }
        }
        for home in &mut self.tabs {
            if &home.id == tab {
                home.window = Some(dest.clone());
            }
        }
        Moved::Applied
    }

    pub fn family(&self, root: &T) -> Vec<T> {
        let mut family = vec![root.clone()];
        let mut grew = true;
        while grew {
            grew = false;
            for group in &self.groups {
                let child_of_family = group
                    .parent
                    .as_ref()
                    .is_some_and(|parent| family.contains(parent));
                if child_of_family && !family.contains(&group.id) {
                    family.push(group.id.clone());
                    grew = true;
                }
            }
        }
        family
    }

    pub fn move_group(&mut self, group: &T, dest: &T) -> Moved {
        let Some((members, home)) = self
            .groups
            .iter()
            .find(|g| &g.id == group)
            .map(|g| (g.members.clone(), g.window.clone()))
        else {
            return Moved::MissingGroup;
        };
        if home.as_ref() == Some(dest) {
            return Moved::Applied;
        }
        if !self.has_window(dest) {
            return Moved::MissingWindow;
        }
        let family = self.family(group);
        for window in &mut self.windows {
            window.tabs.retain(|t| !members.contains(t));
        }
        self.forget_active(&members, Some(dest));
        if let Some(window) = self.windows.iter_mut().find(|w| &w.id == dest) {
            for member in &members {
                if !window.tabs.contains(member) {
                    window.tabs.push(member.clone());
                }
            }
        }
        for other in &mut self.groups {
            if family.contains(&other.id) {
                other.window = Some(dest.clone());
                if &other.id == group {
                    other.parent = None;
                } else {
                    other.members.retain(|t| members.contains(t));
                }
            } else {
                other.members.retain(|t| !members.contains(t));
            }
        }
        for home in &mut self.tabs {
            if members.contains(&home.id) {
                home.window = Some(dest.clone());
            }
        }
        Moved::Applied
    }
}
