use std::cell::RefCell;

use super::{BoundedLru, Favicon, MAX_TAB_FAVICONS, MAX_TAB_FAVICONS_BYTES, favicon_of};

#[derive(Clone)]
struct PinnedSiteIcon {
    host: String,
    icon: Option<String>,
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
    pub icon: String,
}

fn known_pinned_site_icon(tab: &ardia_state::TabId, host: &str) -> Option<PinnedSiteIcon> {
    PINNED_SITE_ICONS.with(|memo| {
        let mut memo = memo.borrow_mut();
        let known = memo.get(tab).cloned()?;
        if known.host == host {
            return Some(known);
        }
        memo.remove(tab);
        None
    })
}

fn keep_pinned_site_icon(tab: &ardia_state::TabId, known: PinnedSiteIcon) {
    let bytes = std::mem::size_of::<PinnedSiteIcon>()
        + tab.as_str().len()
        + known.host.len()
        + known.icon.as_ref().map_or(0, String::len)
        + known.left_on.as_ref().map_or(0, String::len);
    PINNED_SITE_ICONS.with(|memo| {
        memo.borrow_mut().insert_sized(tab.clone(), known, bytes);
    });
}

pub fn pinned_tile_face(tab: &ardia_state::tabs::Tab) -> Option<PinnedFace> {
    if !tab
        .pin
        .as_ref()
        .is_some_and(ardia_state::model::TabPin::is_tile)
    {
        return None;
    }
    let pinned = tab.pinned_url.as_deref().filter(|url| !url.is_empty())?;
    let home = ardia_state::omnibox::url::host_of(pinned);
    if home.is_empty() || tab.url.is_empty() {
        return None;
    }
    let shown = tab
        .favicon
        .as_deref()
        .map(str::trim)
        .filter(|icon| !icon.is_empty());
    let known = known_pinned_site_icon(&tab.id, &home);
    let face = |icon: String| PinnedFace {
        favicon: favicon_of(pinned, Some(&icon), tab.custom_icon.as_deref(), ""),
        page: pinned.to_owned(),
        icon,
    };
    if ardia_state::omnibox::url::host_of(&tab.url) != home {
        let fresh = known.is_none();
        let mut known = known.unwrap_or(PinnedSiteIcon {
            host: home,
            icon: None,
            left_on: None,
        });
        if fresh || known.left_on.as_deref() != shown {
            known.left_on = shown.map(str::to_owned);
            keep_pinned_site_icon(&tab.id, known.clone());
            if known.icon.is_some() && shown.is_some() && known.icon.as_deref() != shown {
                ardia_telemetry::counts::count("top_app_pinned_icons_kept");
            }
        }
        return known.icon.map(face);
    }
    let Some(icon) = shown else {
        return known?.icon.map(face);
    };
    if known.is_none_or(|known| known.icon.as_deref() != Some(icon) || known.left_on.is_some()) {
        keep_pinned_site_icon(
            &tab.id,
            PinnedSiteIcon {
                host: home,
                icon: Some(icon.to_owned()),
                left_on: None,
            },
        );
    }
    None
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
    if shown.is_some() && ardia_state::omnibox::url::host_of(url) == home {
        return None;
    }
    PINNED_SITE_ICONS.with(|memo| {
        let memo = memo.borrow();
        let known = &memo.entries.get(tab)?.value;
        if known.host != home {
            return None;
        }
        Some(favicon_of(
            pinned,
            Some(known.icon.as_deref()?),
            custom_icon,
            "",
        ))
    })
}
