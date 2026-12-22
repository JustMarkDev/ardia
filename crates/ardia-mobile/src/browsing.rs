use std::sync::Arc;

use ardia_browsing_core::adaptive_dark::SiteChoice;
use ardia_browsing_core::air_traffic::LinkCondition;
use ardia_mobile_store::hidden_elements::HiddenElement;
use ardia_mobile_store::now_ms;
use ardia_mobile_store::reading_list::ReadingItem;
use ardia_omnibox::safety::{UrlKind, UrlSource, validate_external_url};

use crate::core::{Core, Inner, Tabs, TabsChange};
use crate::error::{CoreError, CoreResult, InvalidReason};
use crate::library::Settings;

pub const MOST_LINK_RULES: usize = 100;

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum AdaptiveDarkChoice {
    Default,
    On,
    Off,
}

impl From<SiteChoice> for AdaptiveDarkChoice {
    fn from(choice: SiteChoice) -> Self {
        match choice {
            SiteChoice::Default => Self::Default,
            SiteChoice::On => Self::On,
            SiteChoice::Off => Self::Off,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct AdaptiveDarkSite {
    pub site: String,
    pub on: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum LinkRuleCondition {
    Any,
    Site { host: String },
    Pattern { pattern: String },
    Contains { text: String },
    Equals { text: String },
}

impl From<LinkRuleCondition> for LinkCondition {
    fn from(condition: LinkRuleCondition) -> Self {
        match condition {
            LinkRuleCondition::Any => Self::Any,
            LinkRuleCondition::Site { host } => Self::Site(host),
            LinkRuleCondition::Pattern { pattern } => Self::Pattern(pattern),
            LinkRuleCondition::Contains { text } => Self::Contains(text),
            LinkRuleCondition::Equals { text } => Self::Equals(text),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct LinkRule {
    pub id: String,
    pub enabled: bool,
    pub condition: LinkRuleCondition,
}

pub(crate) fn web_page_url(url: &str) -> Option<String> {
    validate_external_url(url, UrlSource::Page)
        .ok()
        .filter(|validated| validated.kind == UrlKind::Web)
        .map(|validated| validated.url)
}

#[uniffi::export]
#[must_use]
pub fn match_air_traffic_rule(rules: Vec<LinkRule>, href: String) -> Option<String> {
    let href = web_page_url(&href)?;
    rules
        .into_iter()
        .take(MOST_LINK_RULES)
        .filter(|rule| rule.enabled)
        .find(|rule| {
            let condition = LinkCondition::from(rule.condition.clone());
            condition.is_valid() && condition.matches(&href)
        })
        .map(|rule| rule.id)
}

#[uniffi::export]
#[must_use]
pub fn link_rule_problem(condition: LinkRuleCondition) -> Option<String> {
    LinkCondition::from(condition).problem().map(str::to_owned)
}

#[uniffi::export]
impl Tabs {
    pub fn reopen_closed_tab(&self, id: String, now_ms: i64) -> CoreResult<TabsChange> {
        Ok(self.inner.store.reopen_closed_tab(&id, now_ms)?.into())
    }

    pub fn close_duplicate_tabs(&self, in_use: Vec<String>, now_ms: i64) -> CoreResult<TabsChange> {
        Ok(self
            .inner
            .store
            .close_duplicate_tabs(&in_use, now_ms)?
            .into())
    }

    #[must_use]
    pub fn duplicate_tab_ids(&self, in_use: Vec<String>) -> Vec<String> {
        self.inner.store.duplicate_tab_ids(&in_use)
    }
}

#[uniffi::export]
impl Settings {
    #[must_use]
    pub fn adaptive_dark_choice(&self, url: String) -> AdaptiveDarkChoice {
        web_page_url(&url).map_or(AdaptiveDarkChoice::Default, |url| {
            self.inner.store.adaptive_dark_choice(&url).into()
        })
    }

    #[must_use]
    pub fn adaptive_dark_applies(&self, url: String, system_dark: bool) -> bool {
        web_page_url(&url)
            .is_some_and(|url| self.inner.store.adaptive_dark_applies(&url, system_dark))
    }

    pub fn toggle_adaptive_dark_site(&self, url: String) -> CoreResult<AdaptiveDarkSite> {
        let url = web_page_url(&url)
            .ok_or_else(|| CoreError::invalid("url", InvalidReason::Malformed))?;
        let toggle = self.inner.store.toggle_adaptive_dark_site(&url)?;
        Ok(AdaptiveDarkSite {
            site: toggle.site,
            on: toggle.on,
        })
    }

    pub fn reset_adaptive_dark_site(&self, site: String) -> CoreResult<bool> {
        Ok(self.inner.store.reset_adaptive_dark_site(&site)?)
    }

    #[must_use]
    pub fn adaptive_dark_sites(&self) -> Vec<AdaptiveDarkSite> {
        self.inner
            .store
            .adaptive_dark_sites()
            .into_iter()
            .map(|(site, on)| AdaptiveDarkSite { site, on })
            .collect()
    }
}

#[derive(uniffi::Object)]
pub struct ReadingList {
    inner: Arc<Inner>,
}

#[derive(uniffi::Object)]
pub struct HiddenElements {
    inner: Arc<Inner>,
}

#[uniffi::export]
impl Core {
    #[must_use]
    pub fn reading_list(&self) -> Arc<ReadingList> {
        Arc::new(ReadingList {
            inner: Arc::clone(&self.inner),
        })
    }

    #[must_use]
    pub fn hidden_elements(&self) -> Arc<HiddenElements> {
        Arc::new(HiddenElements {
            inner: Arc::clone(&self.inner),
        })
    }
}

#[uniffi::export]
impl ReadingList {
    pub async fn add(&self, url: String, title: String) -> CoreResult<ReadingItem> {
        let url = web_page_url(&url)
            .ok_or_else(|| CoreError::invalid("url", InvalidReason::Malformed))?;
        let store = Arc::clone(&self.inner.store);
        self.inner
            .worker
            .run(move || Ok(store.add_to_reading_list(&url, &title, now_ms())?))
            .await
    }

    pub async fn list(&self, unread_only: bool, limit: u32) -> CoreResult<Vec<ReadingItem>> {
        let store = Arc::clone(&self.inner.store);
        self.inner
            .worker
            .run(move || Ok(store.reading_list(unread_only, limit)?))
            .await
    }

    pub async fn mark_read(&self, url: String, read: bool) -> CoreResult<bool> {
        let store = Arc::clone(&self.inner.store);
        self.inner
            .worker
            .run(move || Ok(store.mark_reading_item(&url, read, now_ms())?))
            .await
    }

    pub async fn remove(&self, urls: Vec<String>) -> CoreResult<u64> {
        let store = Arc::clone(&self.inner.store);
        self.inner
            .worker
            .run(move || Ok(store.remove_from_reading_list(urls)?))
            .await
    }
}

#[uniffi::export]
impl HiddenElements {
    pub async fn add(&self, host: String, selector: String) -> CoreResult<HiddenElement> {
        let store = Arc::clone(&self.inner.store);
        self.inner
            .worker
            .run(move || Ok(store.add_hidden_element(&host, &selector, now_ms())?))
            .await
    }

    pub async fn list(&self, host: String) -> CoreResult<Vec<HiddenElement>> {
        let store = Arc::clone(&self.inner.store);
        self.inner
            .worker
            .run(move || Ok(store.hidden_elements(&host)?))
            .await
    }

    pub async fn hosts(&self) -> CoreResult<Vec<String>> {
        let store = Arc::clone(&self.inner.store);
        self.inner
            .worker
            .run(move || Ok(store.hidden_element_hosts()?))
            .await
    }

    pub async fn remove(&self, host: String, selector: String) -> CoreResult<bool> {
        let store = Arc::clone(&self.inner.store);
        self.inner
            .worker
            .run(move || Ok(store.remove_hidden_element(&host, &selector)?))
            .await
    }

    pub async fn clear_for_host(&self, host: String) -> CoreResult<u64> {
        let store = Arc::clone(&self.inner.store);
        self.inner
            .worker
            .run(move || Ok(store.clear_hidden_elements(&host)?))
            .await
    }
}
