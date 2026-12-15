use std::collections::BTreeMap;

use ardia_browsing_core::adaptive_dark::{self, SiteChoice, SiteToggle, ToggleSiteError};
use ardia_omnibox::site_search::CustomSiteSearch;

use crate::hidden_elements::{self, HiddenElement};
use crate::reading_list::{self, MOST_READING_ITEMS, ReadingItem};
use crate::settings::{self, adaptive_dark_sites_from, custom_site_searches_of};
use crate::{SettingKey, SettingValue, Store, StoreError, StoreResult};

const NIGHT_SHADE_OFF: &str = "disabled";
const NIGHT_SHADE_ALWAYS: &str = "always";

fn text_of(value: &SettingValue) -> &str {
    match value {
        SettingValue::Text(text) => text,
        SettingValue::Bool(_) | SettingValue::Number(_) | SettingValue::Unset => "",
    }
}

fn sites_in(settings: &settings::Settings) -> BTreeMap<String, bool> {
    adaptive_dark_sites_from(text_of(&settings.get(SettingKey::AdaptiveDarkSites)))
        .unwrap_or_default()
}

fn adapts_everywhere(settings: &settings::Settings) -> bool {
    text_of(&settings.get(SettingKey::NightShade)) != NIGHT_SHADE_OFF
}

fn sites_value(sites: &BTreeMap<String, bool>) -> StoreResult<SettingValue> {
    serde_json::to_string(sites)
        .map(SettingValue::Text)
        .map_err(|_| StoreError::Invalid("adaptive dark sites"))
}

impl Store {
    #[must_use]
    pub fn adaptive_dark_sites(&self) -> BTreeMap<String, bool> {
        sites_in(&self.settings.read())
    }

    #[must_use]
    pub fn adaptive_dark_choice(&self, url: &str) -> SiteChoice {
        let sites = self.adaptive_dark_sites();
        adaptive_dark::site_choice_for(url, |site| sites.get(site).copied())
    }

    #[must_use]
    pub fn adaptive_dark_applies(&self, url: &str, system_dark: bool) -> bool {
        let settings = self.settings.read();
        let page_dark =
            system_dark || text_of(&settings.get(SettingKey::NightShade)) == NIGHT_SHADE_ALWAYS;
        let sites = sites_in(&settings);
        adaptive_dark::adapts(url, page_dark, adapts_everywhere(&settings), |site| {
            sites.get(site).copied()
        })
    }

    pub fn toggle_adaptive_dark_site(&self, url: &str) -> StoreResult<SiteToggle> {
        self.update_setting(SettingKey::AdaptiveDarkSites, |settings| {
            let mut sites = sites_in(settings);
            let toggle =
                adaptive_dark::toggle_site(url, adapts_everywhere(settings), sites.len(), |site| {
                    sites.get(site).copied()
                })
                .map_err(|error| match error {
                    ToggleSiteError::InvalidSite => StoreError::Invalid("site"),
                    ToggleSiteError::LimitReached => StoreError::TooLarge {
                        field: "adaptive dark sites",
                        limit: u64::try_from(adaptive_dark::MAX_SITES).unwrap_or(u64::MAX),
                    },
                })?;
            match toggle.kept {
                Some(on) => sites.insert(toggle.site.clone(), on),
                None => sites.remove(&toggle.site),
            };
            Ok((Some(sites_value(&sites)?), toggle))
        })
    }

    pub fn reset_adaptive_dark_site(&self, site: &str) -> StoreResult<bool> {
        let site = adaptive_dark::normalize_site(site.trim()).ok_or(StoreError::Invalid("site"))?;
        self.update_setting(SettingKey::AdaptiveDarkSites, |settings| {
            let mut sites = sites_in(settings);
            if sites.remove(&site).is_none() {
                return Ok((None, false));
            }
            Ok((Some(sites_value(&sites)?), true))
        })
    }

    #[must_use]
    pub fn custom_site_searches(&self) -> Vec<CustomSiteSearch> {
        custom_site_searches_of(text_of(&self.setting(SettingKey::CustomSiteSearches)))
            .unwrap_or_default()
    }

    pub fn update_custom_site_searches<T>(
        &self,
        change: impl FnOnce(&mut Vec<CustomSiteSearch>) -> T,
    ) -> StoreResult<T> {
        self.update_setting(SettingKey::CustomSiteSearches, |settings| {
            let mut sites =
                custom_site_searches_of(text_of(&settings.get(SettingKey::CustomSiteSearches)))
                    .unwrap_or_default();
            let out = change(&mut sites);
            let raw =
                serde_json::to_string(&sites).map_err(|_| StoreError::Invalid("site searches"))?;
            Ok((Some(SettingValue::Text(raw)), out))
        })
    }

    pub fn add_to_reading_list(
        &self,
        url: &str,
        title: &str,
        now: i64,
    ) -> StoreResult<ReadingItem> {
        let url = url.to_owned();
        let title = title.to_owned();
        self.db
            .write(move |tx| reading_list::add(tx, &url, &title, now))
    }

    pub fn reading_list(&self, unread_only: bool, limit: u32) -> StoreResult<Vec<ReadingItem>> {
        self.db.writer().flush()?;
        self.db
            .read(|conn| reading_list::list(conn, unread_only, limit))
    }

    pub fn mark_reading_item(&self, url: &str, read: bool, now: i64) -> StoreResult<bool> {
        let url = url.to_owned();
        self.db
            .write(move |tx| reading_list::mark_read(tx, &url, read, now))
    }

    pub fn remove_from_reading_list(&self, urls: Vec<String>) -> StoreResult<u64> {
        if urls.len() > usize::try_from(MOST_READING_ITEMS).unwrap_or(usize::MAX) {
            return Err(StoreError::Invalid("reading list urls"));
        }
        self.db.write(move |tx| reading_list::remove(tx, &urls))
    }

    pub fn add_hidden_element(
        &self,
        host: &str,
        selector: &str,
        now: i64,
    ) -> StoreResult<HiddenElement> {
        let host = host.to_owned();
        let selector = selector.to_owned();
        self.db
            .write(move |tx| hidden_elements::add(tx, &host, &selector, now))
    }

    pub fn hidden_elements(&self, host: &str) -> StoreResult<Vec<HiddenElement>> {
        self.db.writer().flush()?;
        self.db.read(|conn| hidden_elements::list(conn, host))
    }

    pub fn hidden_element_hosts(&self) -> StoreResult<Vec<String>> {
        self.db.writer().flush()?;
        self.db.read(hidden_elements::hosts)
    }

    pub fn remove_hidden_element(&self, host: &str, selector: &str) -> StoreResult<bool> {
        let host = host.to_owned();
        let selector = selector.to_owned();
        self.db
            .write(move |tx| hidden_elements::remove(tx, &host, &selector))
    }

    pub fn clear_hidden_elements(&self, host: &str) -> StoreResult<u64> {
        let host = host.to_owned();
        self.db
            .write(move |tx| hidden_elements::clear_host(tx, &host))
    }
}
