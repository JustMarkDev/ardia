use super::to_engine_url;

const APP_PAGES: &[&str] = &[
    "history",
    "bookmarks",
    "downloads",
    "plugin",
    #[cfg(debug_assertions)]
    "design-system",
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AppRoute {
    Page(&'static str),
    Settings(Option<String>),
    NewTab,
    Engine(String),
}

pub fn app_url_route(url: &str) -> Option<AppRoute> {
    let url = &crate::new_tab::app_new_tab_address(url.to_owned());
    let rest = url
        .strip_prefix("ardia://")
        .filter(|r| !r.is_empty() && !r.starts_with(['/', '?', '#']))?;
    let (host, path) = super::split_authority(rest);
    let host = host.to_lowercase();
    if let Some(page) = APP_PAGES.iter().find(|p| **p == host) {
        return Some(AppRoute::Page(page));
    }
    match host.as_str() {
        "newtab" => Some(AppRoute::NewTab),
        "settings" => {
            let path = path.split(['?', '#']).next()?;
            Some(AppRoute::Settings(
                path.split('/').find(|s| !s.is_empty()).map(str::to_owned),
            ))
        }
        _ => Some(AppRoute::Engine(to_engine_url(url))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn component_gallery_is_a_debug_page_only() {
        assert_eq!(
            app_url_route("ardia://components"),
            Some(AppRoute::Engine("chrome://components".into()))
        );
        let gallery = app_url_route("ardia://design-system");
        if cfg!(debug_assertions) {
            assert_eq!(gallery, Some(AppRoute::Page("design-system")));
        } else {
            assert_eq!(
                gallery,
                Some(AppRoute::Engine("chrome://design-system".into()))
            );
        }
    }
}
