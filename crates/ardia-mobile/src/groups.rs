use std::sync::Arc;

use ardia_mobile_store::tab_groups::{TabGroup, TidyOutcome};

use crate::core::{Core, Inner};
use crate::error::CoreResult;

#[derive(uniffi::Object)]
pub struct TabGroups {
    inner: Arc<Inner>,
}

#[uniffi::export]
impl Core {
    #[must_use]
    pub fn tab_groups(&self) -> Arc<TabGroups> {
        Arc::new(TabGroups {
            inner: Arc::clone(&self.inner),
        })
    }
}

#[uniffi::export]
impl TabGroups {
    #[must_use]
    pub fn revision(&self) -> u64 {
        self.inner.store.groups_revision()
    }

    #[must_use]
    pub fn list(&self) -> Vec<TabGroup> {
        self.inner.store.tab_groups()
    }

    pub fn create(&self, name: String, tab_ids: Vec<String>, now_ms: i64) -> CoreResult<TabGroup> {
        Ok(self.inner.store.create_tab_group(&name, &tab_ids, now_ms)?)
    }

    pub fn rename(&self, id: String, name: String) -> CoreResult<bool> {
        Ok(self.inner.store.rename_tab_group(&id, &name)?)
    }

    pub fn set_collapsed(&self, id: String, collapsed: bool) -> CoreResult<bool> {
        Ok(self.inner.store.set_tab_group_collapsed(&id, collapsed)?)
    }

    pub fn add_tabs(&self, id: String, tab_ids: Vec<String>) -> CoreResult<bool> {
        Ok(self.inner.store.add_to_tab_group(&id, &tab_ids)?)
    }

    pub fn remove_tabs(&self, tab_ids: Vec<String>) -> CoreResult<bool> {
        Ok(self.inner.store.remove_from_tab_groups(&tab_ids)?)
    }

    pub fn ungroup(&self, id: String) -> CoreResult<bool> {
        Ok(self.inner.store.ungroup_tab_group(&id)?)
    }

    pub fn tidy(&self, tab_ids: Vec<String>, now_ms: i64) -> CoreResult<TidyOutcome> {
        Ok(self.inner.store.tidy_tabs(&tab_ids, now_ms)?)
    }
}
