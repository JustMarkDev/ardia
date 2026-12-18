use super::{Favicon, Icon, UiHost, resolve_tab_favicon};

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

pub(super) fn shows_page_icon(favicon: &Favicon) -> bool {
    matches!(
        favicon,
        Favicon::Remote { .. } | Favicon::Site(_) | Favicon::Letter(_) | Favicon::Glyph(_)
    )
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
