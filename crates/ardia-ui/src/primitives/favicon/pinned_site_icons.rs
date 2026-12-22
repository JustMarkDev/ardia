use std::cell::RefCell;
use std::sync::Arc;

use ardia_state::shared_hosts::same_app;
use ardia_state::tabs::PinnedFavicon;

use super::{BoundedLru, Favicon, MAX_TAB_FAVICONS, MAX_TAB_FAVICONS_BYTES, favicon_of};

struct PinnedSiteIcon {
    pinned: Arc<PinnedFavicon>,
    left_on: Option<String>,
}

thread_local! {
    static PINNED_SITE_ICONS: RefCell<BoundedLru<ardia_state::TabId, PinnedSiteIcon>> =
        RefCell::new(BoundedLru::with_max_bytes(
            MAX_TAB_FAVICONS,
            MAX_TAB_FAVICONS_BYTES,
        ));
}

#[derive(Clone, Debug, PartialEq)]
pub struct PinnedFace {
    pub favicon: Favicon,
    pub page: String,
    pub icon: Option<String>,
}

fn keep_pinned_site_icon(tab: &ardia_state::TabId, known: PinnedSiteIcon) {
    let bytes = std::mem::size_of::<PinnedSiteIcon>()
        + tab.as_str().len()
        + std::mem::size_of::<PinnedFavicon>()
        + known.pinned.host.len()
        + known.pinned.icon.as_ref().map_or(0, String::len)
        + known.left_on.as_ref().map_or(0, String::len);
    PINNED_SITE_ICONS.with(|memo| {
        memo.borrow_mut().insert_sized(tab.clone(), known, bytes);
    });
}

fn forget_pinned_site_icon(tab: &ardia_state::TabId) {
    PINNED_SITE_ICONS.with_borrow_mut(|memo| {
        memo.remove(tab);
    });
}

pub fn pinned_tile_face(tab: &ardia_state::tabs::Tab) -> Option<PinnedFace> {
    if !ardia_state::pin_share::is_top_app(tab) {
        return None;
    }
    let pinned = tab
        .pinned_url
        .as_deref()
        .filter(|url| !ardia_state::tabs::is_blank_address(url))?;
    let home = ardia_state::omnibox::url::host_of(pinned);
    if home.is_empty() || tab.url.is_empty() {
        return None;
    }
    let shown = tab
        .favicon
        .as_deref()
        .map(str::trim)
        .filter(|icon| !icon.is_empty());
    let Some(known) = tab
        .pinned_favicon
        .as_ref()
        .filter(|known| known.host == home)
    else {
        forget_pinned_site_icon(&tab.id);
        return None;
    };
    let away = ardia_state::omnibox::url::host_of(&tab.url) != home;
    let in_another_app = !away && !same_app(pinned, &tab.url);
    let without_icon = (in_another_app && tab.favicon_cleared()).then(|| {
        Arc::new(PinnedFavicon {
            host: home.clone(),
            icon: None,
        })
    });
    let known = without_icon.as_ref().unwrap_or(known);
    let face = |icon: Option<String>| PinnedFace {
        favicon: favicon_of(pinned, icon.as_deref(), tab.custom_icon.as_deref(), ""),
        page: pinned.to_owned(),
        icon,
    };
    let left_on = shown.filter(|_| away);
    let changed = PINNED_SITE_ICONS.with_borrow_mut(|memo| {
        memo.get(&tab.id)
            .is_none_or(|last| last.pinned != *known || last.left_on.as_deref() != left_on)
    });
    if changed {
        if left_on.is_some() && known.icon.is_some() && left_on != known.icon.as_deref() {
            ardia_telemetry::counts::count("top_app_pinned_icons_kept");
        }
        keep_pinned_site_icon(
            &tab.id,
            PinnedSiteIcon {
                pinned: Arc::clone(known),
                left_on: left_on.map(str::to_owned),
            },
        );
    }
    if away {
        return Some(face(known.icon.clone()));
    }
    let shows_its_own = shown.is_some() && (in_another_app || shown == known.icon.as_deref());
    (!shows_its_own).then(|| face(known.icon.clone()))
}

pub(crate) fn pinned_site_mark(
    tab: &str,
    pinned: &str,
    url: &str,
    shown: Option<&str>,
    custom_icon: Option<&str>,
) -> Option<Favicon> {
    let home = ardia_state::omnibox::url::host_of(pinned);
    if home.is_empty() || url.is_empty() {
        return None;
    }
    let shown = shown.map(str::trim).filter(|icon| !icon.is_empty());
    PINNED_SITE_ICONS.with(|memo| {
        let memo = memo.borrow();
        let known = &memo.peek(tab)?.pinned;
        if known.host != home
            || (shown.is_some()
                && ardia_state::omnibox::url::host_of(url) == home
                && (shown == known.icon.as_deref() || !same_app(pinned, url)))
        {
            return None;
        }
        Some(favicon_of(pinned, known.icon.as_deref(), custom_icon, ""))
    })
}
