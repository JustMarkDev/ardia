use super::*;

pub struct ScopeSources<'a> {
    pub engines: &'a [SearchEngine],
    pub custom_sites: &'a [CustomSiteSearch],
    pub hosts: &'a [String],
    pub providers: &'a [KeywordProvider],
    pub hosts_sorted: bool,
}

impl ScopeSources<'_> {
    fn contains(&self, host: &str) -> bool {
        if self.hosts_sorted {
            self.hosts
                .binary_search_by(|h| h.as_str().cmp(host))
                .is_ok()
        } else {
            self.hosts.iter().any(|h| h == host)
        }
    }
}

pub fn find_scope(text: &str, sources: &ScopeSources<'_>) -> Option<SearchScope> {
    find_scope_with_hosts(text, sources, &|host| sources.contains(host))
}

pub fn offered_site_search(
    typed: &str,
    completion: &str,
    sources: &ScopeSources<'_>,
) -> Option<SearchScope> {
    offered_site_search_with_hosts(typed, completion, sources, &|host| sources.contains(host))
}

pub fn keyword_scope(text: &str, sources: &ScopeSources<'_>) -> Option<SearchScope> {
    keyword_scope_with_hosts(text, sources, &|host| sources.contains(host))
}
