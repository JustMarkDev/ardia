use ardia_state::TabId;

use super::Bridge;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct HomeDocument {
    pub count: i32,
    pub history_index: Option<usize>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum HomeOverNewTab {
    Pending,
    Committed(i32),
}

#[derive(Default, Debug, PartialEq)]
pub(crate) struct TabHomeState {
    pub pending_auto_home: bool,
    pub document: Option<HomeDocument>,
    pub over_new_tab: Option<HomeOverNewTab>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum ReloadOnBind {
    Soft,
    Hard,
}

impl Bridge {
    pub(crate) fn set_home_document(&mut self, tab: &TabId, doc: Option<HomeDocument>) {
        if let Some(doc) = doc.filter(|doc| doc.count > 0) {
            self.runtime_mut(tab).engine.home.document = Some(doc);
        } else if let Some(runtime) = self.tab_runtime.get_mut(tab) {
            runtime.engine.home.document = None;
        }
    }

    pub(crate) fn set_home_over_new_tab(&mut self, tab: &TabId, base: Option<HomeOverNewTab>) {
        if let Some(base) = base.filter(|base| match base {
            HomeOverNewTab::Pending => true,
            HomeOverNewTab::Committed(count) => *count > 0,
        }) {
            self.runtime_mut(tab).engine.home.over_new_tab = Some(base);
        } else if let Some(runtime) = self.tab_runtime.get_mut(tab) {
            runtime.engine.home.over_new_tab = None;
        }
    }

    pub(crate) fn hard_reload_on_bind(&self, tab: &TabId) -> bool {
        self.runtime(tab).reload_on_bind == Some(ReloadOnBind::Hard)
    }

    pub(crate) fn defer_reload(&mut self, tab: &TabId, ignore_cache: bool) {
        self.may_have_reloads = true;
        self.runtime_mut(tab).reload_on_bind = Some(if ignore_cache {
            ReloadOnBind::Hard
        } else {
            ReloadOnBind::Soft
        });
    }

    pub(crate) fn cancel_reload(&mut self, tab: &TabId) {
        if let Some(runtime) = self.tab_runtime.get_mut(tab) {
            runtime.reload_on_bind = None;
        }
    }

    pub(crate) fn leave_engine_new_tab(&mut self, tab: &TabId) -> bool {
        let left = self.tab_runtime.get_mut(tab).is_some_and(|runtime| {
            runtime.consumed_auto_home = false;
            runtime.engine.home.pending_auto_home = false;
            std::mem::take(&mut runtime.engine.new_tab)
        });
        if left {
            self.new_tab_pages.cancel_waiter(tab);
        }
        left
    }
}
