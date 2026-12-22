use std::collections::HashSet;
use std::iter::once;
use std::sync::Arc;

use ardia_mobile_sync::companion::pinned::{ViewPinnedSection, ViewPinnedTab};
use ardia_mobile_sync::companion::view::{ViewBookmark, ViewProfile};

use crate::core::History;
use crate::error::CoreResult;

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ListedIcons {
    pub sites: Vec<String>,
    pub icons: Vec<String>,
}

#[derive(Default)]
struct ShownRows {
    sites: HashSet<String>,
    icons: Vec<String>,
}

fn site_of(url: &str) -> Option<String> {
    let (scheme, rest) = url.split_once("://")?;
    let host = rest.split(['/', '?', '#', '\\']).next()?;
    Some(format!("{scheme}://{host}"))
}

impl ShownRows {
    fn add(&mut self, url: &str, icon: Option<&str>) {
        self.sites.extend(site_of(url));
        self.icons.extend(icon.map(str::to_owned));
    }

    fn add_profile(&mut self, profile: &ViewProfile) {
        self.add_bookmarks(&profile.bookmarks);
        self.add_sections(&profile.pinned.sections);
        for tab in profile.device_tabs.iter().flat_map(|device| &device.tabs) {
            self.add(&tab.url, None);
        }
        for tile in &profile.pinned.tiles {
            for tab in once(&tile.tab).chain(tile.folder.iter().flatten()) {
                self.add_pin(tab);
            }
        }
    }

    fn add_pin(&mut self, tab: &ViewPinnedTab) {
        self.add(&tab.url, tab.icon.as_deref());
    }

    fn add_sections(&mut self, sections: &[ViewPinnedSection]) {
        for section in sections {
            match section {
                ViewPinnedSection::Tab(tab) => self.add_pin(tab),
                ViewPinnedSection::Group(group) => self.add_sections(&group.items),
            }
        }
    }

    fn add_bookmarks(&mut self, bookmarks: &[ViewBookmark]) {
        for bookmark in bookmarks {
            self.add(bookmark.url.as_deref().unwrap_or_default(), None);
            self.add_bookmarks(bookmark.children.as_deref().unwrap_or_default());
        }
    }
}

#[uniffi::export]
impl History {
    pub async fn listed_icons(
        &self,
        synced: Vec<ViewProfile>,
        other_pages: Vec<String>,
    ) -> CoreResult<ListedIcons> {
        let store = Arc::clone(&self.inner.store);
        let work = move || {
            let mut shown = ShownRows::default();
            store.for_each_shown_page(|url, icon| shown.add(url, icon))?;
            shown
                .sites
                .extend(other_pages.iter().filter_map(|url| site_of(url)));
            for profile in &synced {
                shown.add_profile(profile);
            }
            Ok(ListedIcons {
                sites: shown.sites.into_iter().collect(),
                icons: shown.icons,
            })
        };
        self.inner.worker.run(work).await
    }
}
