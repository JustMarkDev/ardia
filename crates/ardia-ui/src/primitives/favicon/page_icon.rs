use std::sync::Arc;

use ardia_state::ProfileId;
use gpui::RenderImage;

use super::{
    Favicon, Icon, UiHost, favicon_of, inked_page_favicon, is_remote_icon, page_favicon_of,
    resolve_favicon,
};

pub trait SiteIcons {
    fn page_favicon_at(
        &self,
        profile: &ProfileId,
        page: &str,
        icon: &str,
    ) -> Option<Arc<RenderImage>>;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PageKind {
    NewTab,
    History,
    Bookmarks,
    Downloads,
    #[cfg(any(debug_assertions, feature = "preview"))]
    Components,
    Plugin,
}

impl PageKind {
    pub fn icon(self) -> Icon {
        match self {
            PageKind::NewTab => Icon::ArdiaMark,
            PageKind::History => Icon::History,
            PageKind::Bookmarks => Icon::Bookmark,
            PageKind::Downloads => Icon::ArrowDownCircle,
            #[cfg(any(debug_assertions, feature = "preview"))]
            PageKind::Components => Icon::Grid,
            PageKind::Plugin => Icon::Puzzle,
        }
    }
}

pub(super) fn page_icon(url: &str) -> Option<Icon> {
    let (scheme, address) = url.trim().split_once("://")?;
    if !scheme.eq_ignore_ascii_case("ardia") {
        return None;
    }
    let host = address.split(['/', '?', '#']).next()?;
    Some(match host.to_ascii_lowercase().as_str() {
        "history" => PageKind::History.icon(),
        "bookmarks" => PageKind::Bookmarks.icon(),
        "downloads" => PageKind::Downloads.icon(),
        "plugin" => PageKind::Plugin.icon(),
        #[cfg(any(debug_assertions, feature = "preview"))]
        "design-system" => PageKind::Components.icon(),
        "settings" => Icon::Gear,
        "extensions" => Icon::PuzzleExtension,
        "flags" => Icon::Flag,
        _ => return None,
    })
}

fn shows_page_icon(favicon: &Favicon) -> bool {
    matches!(
        favicon,
        Favicon::Remote { .. } | Favicon::Site(_) | Favicon::Letter(_) | Favicon::Glyph(_)
    )
}

pub fn resolve_tab_favicon(
    favicon: Favicon,
    page: &str,
    live: bool,
    host: &dyn UiHost,
    profile: &ProfileId,
) -> Favicon {
    if !shows_page_icon(&favicon) {
        return resolve_favicon(favicon, host, profile);
    }
    if live && matches!(favicon, Favicon::Remote { .. }) {
        let downloaded = resolve_favicon(favicon.clone(), host, profile);
        if matches!(downloaded, Favicon::Image(_) | Favicon::Template { .. }) {
            return downloaded;
        }
    }
    let Favicon::Remote { url, .. } = &favicon else {
        return page_favicon_of(host, profile, page).unwrap_or(favicon);
    };
    if let Some(image) = host.page_favicon_at(profile, page, url) {
        return inked_page_favicon(image, host, profile, page);
    }
    let own = resolve_favicon(favicon, host, profile);
    if !shows_page_icon(&own) {
        return own;
    }
    page_favicon_of(host, profile, page).unwrap_or(own)
}

pub fn resolve_history_favicon(
    page: &str,
    icon: Option<&str>,
    label: &str,
    host: &dyn UiHost,
    profile: &ProfileId,
) -> Favicon {
    let address = icon.map(str::trim).filter(|icon| is_remote_icon(icon));
    let of_page = match address {
        Some(icon) => host.page_favicon_at(profile, page, icon),
        None => host.page_favicon(profile, page),
    };
    if let Some(image) = of_page {
        return Favicon::Image(image);
    }
    let own = resolve_favicon(favicon_of(page, icon, None, label), host, profile);
    if address.is_none() || !shows_page_icon(&own) {
        return own;
    }
    host.page_favicon(profile, page).map_or(own, Favicon::Image)
}

pub fn resolve_listed_favicon(
    tab: &ardia_state::tabs::Tab,
    favicon: Favicon,
    host: &dyn UiHost,
) -> Favicon {
    if tab.favicon_cleared() {
        return favicon;
    }
    resolve_tab_favicon(
        favicon,
        &tab.url,
        tab.has_live_favicon(),
        host,
        &tab.profile_id,
    )
}
