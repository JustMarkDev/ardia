#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BootTarget<T> {
    pub window: Option<T>,
    pub profile: Option<T>,
    pub active_tab: Option<T>,
}

pub fn boot_window<'a, T: PartialEq>(
    focused: Option<&'a T>,
    window_order: &'a [T],
    windows: &'a [T],
) -> Option<&'a T> {
    let exists = |id: &&T| windows.contains(*id);
    focused
        .filter(exists)
        .or_else(|| window_order.iter().find(exists))
        .or_else(|| windows.first())
}

impl<T: PartialEq> BootTarget<T> {
    pub fn eager_window(&self, key: &T) -> bool {
        self.window.as_ref() == Some(key)
    }

    pub fn eager_profile(&self, key: &T) -> bool {
        self.window.is_some() && self.profile.as_ref() == Some(key)
    }

    pub fn eager_placed(&self, window: Option<&T>, profile: Option<&T>) -> bool {
        self.window.is_some() && window == self.window.as_ref() && profile == self.profile.as_ref()
    }

    pub fn eager_split(&self, window: Option<&T>) -> bool {
        self.window.is_some() && window == self.window.as_ref()
    }

    pub fn eager_tab(&self, key: &T, window: Option<&T>, profile: Option<&T>) -> bool {
        self.eager_placed(window, profile)
            || (self.window.is_some() && self.active_tab.as_ref() == Some(key))
    }
}

pub fn merge_ordered<R>(
    mut eager: Vec<R>,
    deferred: Vec<R>,
    order: impl Fn(&R, &R) -> std::cmp::Ordering,
) -> Vec<R> {
    eager.extend(deferred);
    eager.sort_by(order);
    eager
}
