use ardia_mobile_store::ids::new_id;
use ardia_omnibox::safety::{LONGEST_QUERY, clamp_text};
use ardia_omnibox::site_search::{
    CustomSiteSearch, POPULAR_SITE_SEARCHES, ScopeKind, ScopeSources, SearchScope, keyword_scope,
    offered_site_search, scoped_search_url, validate_site_search,
};

use crate::browsing::web_page_url;
use crate::error::CoreResult;
use crate::omnibox::Omnibox;

const LONGEST_SCOPE_INPUT: usize = 256;

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct SiteSearchInfo {
    pub id: String,
    pub name: String,
    pub keyword: String,
    pub url: String,
    pub host: String,
    pub brand_color: Option<String>,
}

impl From<CustomSiteSearch> for SiteSearchInfo {
    fn from(site: CustomSiteSearch) -> Self {
        Self {
            host: site.host(),
            id: site.id,
            name: site.name,
            keyword: site.keyword,
            url: site.url,
            brand_color: site.brand_color,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum SiteSearchSave {
    Saved { search: SiteSearchInfo },
    Refused { message: String },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum SearchScopeKind {
    Engine,
    Site,
    History,
    Provider,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct SearchScopeInfo {
    pub kind: SearchScopeKind,
    pub name: String,
    pub host: String,
    pub url: String,
    pub engine_id: Option<String>,
    pub custom_site_id: Option<String>,
    pub brand_color: Option<String>,
}

impl From<SearchScope> for SearchScopeInfo {
    fn from(scope: SearchScope) -> Self {
        Self {
            kind: match scope.kind {
                ScopeKind::Engine => SearchScopeKind::Engine,
                ScopeKind::Site => SearchScopeKind::Site,
                ScopeKind::History => SearchScopeKind::History,
                ScopeKind::Provider => SearchScopeKind::Provider,
            },
            name: scope.name,
            host: scope.host,
            url: scope.url,
            engine_id: scope.engine_id,
            custom_site_id: scope.custom_site_id,
            brand_color: scope.brand_color,
        }
    }
}

impl Omnibox {
    fn with_sources<T>(&self, work: impl FnOnce(&ScopeSources<'_>) -> T) -> T {
        let (engines, _) = self.inner.omnibox.engines();
        let custom_sites = self.inner.store.custom_site_searches();
        work(&ScopeSources {
            engines: &engines,
            custom_sites: &custom_sites,
            hosts: &[],
            providers: &[],
            hosts_sorted: true,
        })
    }

    fn known_scope(&self, scope: SearchScopeInfo) -> Option<SearchScope> {
        let (engines, _) = self.inner.omnibox.engines();
        let fallback = matches!(
            scope.kind,
            SearchScopeKind::History | SearchScopeKind::Provider
        );
        let known = if scope.url.is_empty() {
            fallback
        } else {
            engines.iter().any(|engine| engine.url == scope.url)
                || POPULAR_SITE_SEARCHES
                    .iter()
                    .any(|site| site.url == scope.url)
                || self
                    .inner
                    .store
                    .custom_site_searches()
                    .iter()
                    .any(|site| site.url == scope.url)
        };
        known.then_some(SearchScope {
            kind: match scope.kind {
                SearchScopeKind::Engine => ScopeKind::Engine,
                SearchScopeKind::Site => ScopeKind::Site,
                SearchScopeKind::History => ScopeKind::History,
                SearchScopeKind::Provider => ScopeKind::Provider,
            },
            name: scope.name,
            host: scope.host,
            url: scope.url,
            engine_id: scope.engine_id,
            provider_id: None,
            custom_site_id: scope.custom_site_id,
            brand_color: scope.brand_color,
        })
    }
}

#[uniffi::export]
impl Omnibox {
    #[must_use]
    pub fn site_searches(&self) -> Vec<SiteSearchInfo> {
        self.inner
            .store
            .custom_site_searches()
            .into_iter()
            .map(SiteSearchInfo::from)
            .collect()
    }

    pub fn save_site_search(
        &self,
        id: Option<String>,
        name: String,
        keyword: String,
        url: String,
        brand_color: String,
    ) -> CoreResult<SiteSearchSave> {
        let (engines, _) = self.inner.omnibox.engines();
        let saved = self.inner.store.update_custom_site_searches(|sites| {
            let checked = validate_site_search(
                &name,
                &keyword,
                &url,
                &brand_color,
                sites,
                &engines,
                id.as_deref(),
            );
            let mut site = match checked {
                Ok(site) => site,
                Err(message) => return SiteSearchSave::Refused { message },
            };
            if let Some(id) = &id {
                let Some(slot) = sites.iter_mut().find(|s| &s.id == id) else {
                    return SiteSearchSave::Refused {
                        message: "That site search no longer exists.".into(),
                    };
                };
                site.id.clone_from(id);
                slot.clone_from(&site);
            } else {
                site.id = new_id();
                sites.push(site.clone());
            }
            SiteSearchSave::Saved {
                search: site.into(),
            }
        })?;
        Ok(saved)
    }

    pub fn remove_site_search(&self, id: String) -> CoreResult<bool> {
        Ok(self.inner.store.update_custom_site_searches(|sites| {
            let before = sites.len();
            sites.retain(|site| site.id != id);
            sites.len() != before
        })?)
    }

    #[must_use]
    pub fn offered_search_scope(
        &self,
        typed: String,
        completion: String,
    ) -> Option<SearchScopeInfo> {
        let typed = clamp_text(&typed, LONGEST_SCOPE_INPUT);
        let completion = clamp_text(&completion, LONGEST_SCOPE_INPUT);
        self.with_sources(|sources| offered_site_search(&typed, &completion, sources))
            .map(SearchScopeInfo::from)
    }

    #[must_use]
    pub fn keyword_search_scope(&self, text: String) -> Option<SearchScopeInfo> {
        let text = clamp_text(&text, LONGEST_SCOPE_INPUT);
        self.with_sources(|sources| keyword_scope(&text, sources))
            .map(SearchScopeInfo::from)
    }

    #[must_use]
    pub fn scoped_search_url(&self, scope: SearchScopeInfo, query: String) -> Option<String> {
        let known = self.known_scope(scope)?;
        let (_, engine) = self.inner.omnibox.engines();
        web_page_url(&scoped_search_url(
            &known,
            &clamp_text(&query, LONGEST_QUERY),
            &engine,
        ))
    }
}
