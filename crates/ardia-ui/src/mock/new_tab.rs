use ardia_state::{Action, WindowId};

use super::{HostCall, MockUiHost};

#[cfg(test)]
use std::collections::{HashMap, HashSet};
#[cfg(test)]
use std::sync::Arc;
#[cfg(test)]
use std::sync::atomic::{AtomicBool, Ordering};

#[cfg(test)]
use ardia_state::TabId;

#[cfg(test)]
#[derive(Default)]
pub(super) struct NewTabHooks {
    pub(super) new_tabs: Vec<(WindowId, ardia_state::NewTab)>,
    pub(super) declined_new_tab_urls: HashSet<String>,
    pub(super) rewritten_new_tab_urls: HashMap<String, Option<String>>,
    pub(super) pending_new_tabs: HashMap<TabId, Arc<AtomicBool>>,
    pub(super) decline_open_window: bool,
}

impl MockUiHost {
    #[cfg(test)]
    pub(crate) fn take_new_tabs(&self) -> Vec<(WindowId, ardia_state::NewTab)> {
        std::mem::take(&mut self.recorded.lock().new_tab_hooks.new_tabs)
    }

    #[cfg(test)]
    pub(crate) fn decline_new_tab_url(&self, url: impl Into<String>) {
        self.recorded
            .lock()
            .new_tab_hooks
            .declined_new_tab_urls
            .insert(url.into());
    }

    #[cfg(test)]
    pub(crate) fn clear_declined_new_tab_urls(&self) {
        self.recorded
            .lock()
            .new_tab_hooks
            .declined_new_tab_urls
            .clear();
    }

    #[cfg(test)]
    pub(crate) fn rewrite_new_tab_url(&self, from: impl Into<String>, to: Option<String>) {
        self.recorded
            .lock()
            .new_tab_hooks
            .rewritten_new_tab_urls
            .insert(from.into(), to);
    }

    #[cfg(test)]
    pub(crate) fn clear_rewritten_new_tab_urls(&self) {
        self.recorded
            .lock()
            .new_tab_hooks
            .rewritten_new_tab_urls
            .clear();
    }

    #[cfg(test)]
    pub(crate) fn retire_pending_new_tab(&self, tab: &TabId) {
        if let Some(pending) = self
            .recorded
            .lock()
            .new_tab_hooks
            .pending_new_tabs
            .remove(tab)
        {
            pending.store(false, Ordering::Release);
        }
    }

    #[cfg(test)]
    pub(crate) fn set_decline_open_window(&self, decline: bool) {
        self.recorded.lock().new_tab_hooks.decline_open_window = decline;
    }

    pub(super) fn save_onboarding_impl(&self, record: crate::host::OnboardingRecord) {
        #[cfg(any(test, feature = "preview"))]
        {
            self.recorded.lock().onboarding_record = Some(record.clone());
        }
        self.record(HostCall::SaveOnboarding(record));
    }

    pub(super) fn dispatch_impl(&self, action: Action) {
        #[cfg(test)]
        if let Action::OpenWindow { .. } = &action
            && self.recorded.lock().new_tab_hooks.decline_open_window
        {
            return;
        }
        if let Action::NewTab { window, tab } = action {
            let _ = self.dispatch_new_tab_impl(window, tab);
            return;
        }
        self.act(action);
    }

    pub(super) fn dispatch_new_tab_impl(
        &self,
        window: WindowId,
        tab: ardia_state::NewTab,
    ) -> Option<crate::host::DispatchedNewTab> {
        #[cfg(test)]
        let (tab, deferred) = {
            let mut tab = tab;
            let mut deferred = false;
            let mut recorded = self.recorded.lock();
            let hooks = &mut recorded.new_tab_hooks;
            hooks.new_tabs.push((window.clone(), tab.clone()));
            if let Some(url) = tab.url.as_deref() {
                if hooks.declined_new_tab_urls.contains(url) {
                    return None;
                }
                if let Some(next) = hooks.rewritten_new_tab_urls.get(url).cloned() {
                    deferred = next.is_none();
                    tab.url = next;
                }
            }
            (tab, deferred)
        };
        match self.store.dispatch(Action::NewTab { window, tab }) {
            Ok(outcome) => outcome.tab.map(|id| {
                #[cfg(test)]
                let pending = if deferred {
                    let flag = Arc::new(AtomicBool::new(true));
                    self.recorded
                        .lock()
                        .new_tab_hooks
                        .pending_new_tabs
                        .insert(id.clone(), flag.clone());
                    Some(flag)
                } else {
                    None
                };
                #[cfg(not(test))]
                let pending = None;
                crate::host::DispatchedNewTab::new(id, pending)
            }),
            Err(error) => {
                log::debug!("mock host action failed: {error}");
                None
            }
        }
    }
}
