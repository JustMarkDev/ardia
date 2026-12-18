use super::Tab;
use crate::omnibox::url::host_of;
use serde::{Deserialize, Serialize};
use std::cell::Cell;
use std::sync::Arc;

pub const MAX_PINNED_FAVICON_BYTES: usize = 256 * 1024;
pub const MAX_PINNED_FAVICON_HOST_BYTES: usize = 2048;

thread_local! {
    static OMIT_PINNED_FAVICONS: Cell<bool> = const { Cell::new(false) };
}

pub(crate) fn without_pinned_favicons<R>(f: impl FnOnce() -> R) -> R {
    struct Reset(bool);
    impl Drop for Reset {
        fn drop(&mut self) {
            OMIT_PINNED_FAVICONS.with(|omit| omit.set(self.0));
        }
    }
    let prev = OMIT_PINNED_FAVICONS.with(|omit| omit.replace(true));
    let _reset = Reset(prev);
    f()
}

pub(super) fn skip_pinned_favicon(icon: &Option<Arc<PinnedFavicon>>) -> bool {
    icon.is_none() || OMIT_PINNED_FAVICONS.with(Cell::get)
}

pub(super) fn pinned_favicon_from_disk<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<Arc<PinnedFavicon>>, D::Error> {
    let icon: Option<Arc<PinnedFavicon>> = crate::json::lenient(deserializer)?;
    Ok(icon.filter(|known| {
        !known.host.is_empty()
            && known.host.len() <= MAX_PINNED_FAVICON_HOST_BYTES
            && known
                .icon
                .as_deref()
                .is_none_or(|s| !s.trim().is_empty() && s.len() <= MAX_PINNED_FAVICON_BYTES)
    }))
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PinnedFavicon {
    pub host: String,
    pub icon: Option<String>,
}

impl Tab {
    pub fn is_pinned(&self) -> bool {
        self.pin.is_some()
    }

    pub fn favicon_reported(&self) -> bool {
        self.live.favicon_navigation.is_some()
            && self.live.favicon_navigation == self.page.navigation_seq()
    }

    pub fn has_live_favicon(&self) -> bool {
        self.live.engine_tab_id.is_some() || self.favicon_reported()
    }

    pub fn favicon_cleared(&self) -> bool {
        self.favicon.is_none() && self.favicon_reported()
    }

    pub fn pin_key(&self) -> &str {
        self.pin_key.as_deref().unwrap_or(self.id.as_str())
    }

    pub fn pin_home(&self) -> &str {
        self.pinned_url
            .as_deref()
            .filter(|u| !u.is_empty())
            .unwrap_or(&self.url)
    }

    pub(crate) fn fallback_pinned_favicon(
        &self,
        copies: &[Arc<Tab>],
    ) -> Option<Arc<PinnedFavicon>> {
        if self.pinned_favicon.is_some() || !crate::pin_share::is_top_app(self) {
            return None;
        }
        let host = host_of(self.pinned_url.as_deref()?);
        copies
            .iter()
            .filter(|copy| crate::pin_share::is_top_app(copy))
            .filter_map(|copy| copy.pinned_favicon.as_ref())
            .find(|icon| !host.is_empty() && icon.host == host)
            .cloned()
    }

    pub(crate) fn remember_pinned_favicon(&mut self) {
        if !crate::pin_share::is_top_app(self) {
            return;
        }
        let host = host_of(self.pinned_url.as_deref().unwrap_or_default());
        if host.is_empty() || host != host_of(&self.url) {
            return;
        }
        let icon = self
            .favicon
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());
        if host.len() > MAX_PINNED_FAVICON_HOST_BYTES
            || icon.is_some_and(|s| s.len() > MAX_PINNED_FAVICON_BYTES)
        {
            self.pinned_favicon = None;
            return;
        }
        if icon.is_none() && !self.favicon_cleared() {
            return;
        }
        self.pinned_favicon = Some(Arc::new(PinnedFavicon {
            host,
            icon: icon.map(str::to_owned),
        }));
    }
}
