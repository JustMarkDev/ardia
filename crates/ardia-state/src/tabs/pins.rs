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
        first_pin_address(self.pinned_url.as_deref(), &self.url).unwrap_or_default()
    }

    pub fn blank_would_drop_pin_home(&self, url: &str) -> bool {
        self.is_pinned() && super::is_blank_address(url) && !self.pin_home().is_empty()
    }

    pub(crate) fn settle_pin_address(&mut self) {
        if self.pin.is_none() {
            return;
        }
        if self.pinned_url.is_none() {
            self.pinned_url = pin_address(&self.url);
        }
        if let Some(home) = blank_pin_home(true, &self.url, self.pinned_url.as_deref()) {
            self.url = home;
        }
    }
}

pub fn pin_address(url: &str) -> Option<String> {
    Some(url.to_owned()).filter(|u| !super::is_blank_address(u))
}

pub fn pin_home_address(pinned_url: Option<&str>, url: &str) -> Option<String> {
    first_pin_address(pinned_url, url).map(str::to_owned)
}

fn first_pin_address<'a>(pinned_url: Option<&'a str>, url: &'a str) -> Option<&'a str> {
    [pinned_url.unwrap_or_default(), url]
        .into_iter()
        .find(|u| !super::is_blank_address(u))
}

pub(crate) fn blank_pin_home(pinned: bool, url: &str, home: Option<&str>) -> Option<String> {
    pin_home_over_blank(pinned, url, home).map(str::to_owned)
}

fn pin_home_over_blank<'a>(pinned: bool, url: &str, home: Option<&'a str>) -> Option<&'a str> {
    let home = home.filter(|home| !super::is_blank_address(home))?;
    (pinned && super::is_blank_address(url)).then_some(home)
}

fn saved_address<'a>(pinned: bool, url: &'a str, home: Option<&'a str>) -> &'a str {
    pin_home_over_blank(pinned, url, home).unwrap_or(url)
}

impl Tab {
    pub fn saved_url(&self) -> &str {
        saved_address(self.is_pinned(), &self.url, self.pinned_url.as_deref())
    }

    pub(crate) fn saved(&self) -> SavedTab<'_> {
        SavedTab(self)
    }

    pub fn live_snapshot(&self) -> super::TabSnapshot {
        super::TabSnapshot {
            url: self.url.clone(),
            ..self.snapshot()
        }
    }
}

impl super::TabSnapshot {
    pub fn saved_url(&self) -> &str {
        saved_address(self.pin.is_some(), &self.url, self.pinned_url.as_deref())
    }
}

pub(crate) struct SavedTab<'a>(&'a Tab);

impl Serialize for SavedTab<'_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let tab = self.0;
        let url = tab.saved_url();
        if url == tab.url {
            return tab.serialize(serializer);
        }
        Tab {
            url: url.to_owned(),
            ..tab.clone()
        }
        .serialize(serializer)
    }
}

impl crate::closed::ParkedPins {
    pub(crate) fn with_pin_homes(mut self) -> Self {
        for pin in &mut self.tabs {
            let snapshot = &mut pin.snapshot;
            let home = snapshot.pinned_url.as_deref();
            if let Some(home) = blank_pin_home(snapshot.pin.is_some(), &snapshot.url, home) {
                snapshot.url = home;
            }
        }
        self
    }
}

impl Tab {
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
        let home = self.pinned_url.as_deref().unwrap_or_default();
        let host = host_of(home);
        if host.is_empty() || host != host_of(&self.url) {
            return;
        }
        let saved = self.pinned_favicon.as_ref();
        if saved.is_some_and(|saved| saved.host == host)
            && !crate::shared_hosts::same_app(home, &self.url)
        {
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::TabPin;
    use crate::{ProfileId, TabId, WindowId};

    const SHEET: &str = "https://docs.google.com/spreadsheets/d/1/edit";
    const DOCUMENT: &str = "https://docs.google.com/document/d/2/edit";

    fn pinned_to(home: &str) -> Tab {
        let profile = ProfileId::default_profile();
        let mut tab = Tab::new(TabId::new("t"), WindowId::new("w"), profile, home, 0);
        tab.pin = Some(TabPin::TILE);
        tab.pinned_url = Some(home.to_owned());
        tab
    }

    fn saved_after(tab: &mut Tab, url: &str, icon: &str) -> String {
        tab.url = url.to_owned();
        tab.favicon = Some(icon.to_owned());
        tab.remember_pinned_favicon();
        let saved = tab.pinned_favicon.as_deref().unwrap();
        saved.icon.clone().unwrap()
    }

    #[test]
    fn a_pinned_sheet_keeps_its_icon_while_another_app_is_open_in_it() {
        let mut tab = pinned_to(SHEET);
        assert_eq!(saved_after(&mut tab, SHEET, "sheet.png"), "sheet.png");
        assert_eq!(saved_after(&mut tab, DOCUMENT, "document.png"), "sheet.png");
        let other_sheet = "https://docs.google.com/spreadsheets/u/0/d/3/edit";
        assert_eq!(saved_after(&mut tab, other_sheet, "new.png"), "new.png");
    }

    #[test]
    fn a_wrong_icon_saved_earlier_is_corrected_by_the_pinned_page() {
        for home in [SHEET, "https://docs.google.com/"] {
            let mut tab = pinned_to(home);
            tab.pinned_favicon = Some(Arc::new(PinnedFavicon {
                host: "docs.google.com".into(),
                icon: Some("wrong.png".into()),
            }));
            let opened = match home {
                SHEET => SHEET,
                _ => "https://docs.google.com/document/u/0/",
            };
            assert_eq!(saved_after(&mut tab, opened, "right.png"), "right.png");
        }
    }

    #[test]
    fn a_pin_on_any_other_site_takes_new_icons_from_all_its_pages() {
        for (home, opened) in [
            (
                "https://chat.example/client/T1/C1",
                "https://chat.example/client/T1/C2",
            ),
            (
                "https://social.example/home",
                "https://social.example/notifications",
            ),
            (
                "https://mail.example/mail/",
                "https://mail.example/mail/u/0/",
            ),
        ] {
            let mut tab = pinned_to(home);
            saved_after(&mut tab, home, "plain.png");
            assert_eq!(
                saved_after(&mut tab, opened, "unread.png"),
                "unread.png",
                "{opened}"
            );
        }
    }
}
