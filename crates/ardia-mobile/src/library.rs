use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use ardia_mobile_store::downloads::{DownloadCursor, DownloadRecord};
use ardia_mobile_store::history::{HistoryDays, VisitCursor};
use ardia_mobile_store::outbox::{self, OutboxAction};
use ardia_mobile_store::{SettingKey, SettingValue, Tab, TabSpaces, now_ms};
use ardia_mobile_sync::companion::view::View;
use parking_lot::Mutex;

use crate::core::{Bookmarks, Downloads, History, Inner, MOST_PAGE, OutboxReport, Tabs};
use crate::error::{CoreError, CoreResult, InvalidReason};
use crate::events::{CoreEvent, EventHub};
use crate::logging::{LogLevel, log};

const MOST_CLOSED: u32 = 100;
const WIDEST_OFFSET_SECONDS: i32 = 18 * 3600;

#[derive(Debug, Clone, PartialEq, Eq)]
struct SpaceName {
    id: String,
    name: String,
    color: Option<String>,
    icon: Option<String>,
    is_default: bool,
}

#[derive(Default)]
pub(crate) struct SpaceBook {
    names: Mutex<Vec<SpaceName>>,
    revision: AtomicU64,
}

impl SpaceBook {
    pub(crate) fn learn(&self, view: &View, hub: &EventHub) {
        let names: Vec<SpaceName> = view
            .profiles
            .iter()
            .map(|p| SpaceName {
                id: p.sync_id.clone(),
                name: p.name.clone(),
                color: p.color.clone(),
                icon: p.icon.clone(),
                is_default: p.is_default,
            })
            .collect();
        let mut current = self.names.lock();
        if *current != names {
            *current = names;
            self.revision.fetch_add(1, Ordering::AcqRel);
            drop(current);
            hub.send(CoreEvent::SpacesChanged);
        }
    }

    fn list(&self, spaces: &TabSpaces, open: &[Tab]) -> Vec<Space> {
        let names = self.names.lock().clone();
        let mut ids: Vec<(String, Option<SpaceName>)> = names
            .into_iter()
            .map(|name| (name.id.clone(), Some(name)))
            .collect();
        for id in spaces.known.iter().chain(spaces.default_id.iter()) {
            if !ids.iter().any(|(known, _)| known == id) {
                ids.push((id.clone(), None));
            }
        }
        ids.into_iter()
            .map(|(id, name)| {
                let open_tabs = open
                    .iter()
                    .filter(|t| spaces.space_of(t.space_id.as_ref()) == Some(&id))
                    .count();
                Space {
                    is_current: spaces.current.as_ref() == Some(&id),
                    is_default: name
                        .as_ref()
                        .map_or_else(|| spaces.default_id.as_ref() == Some(&id), |n| n.is_default),
                    name: name.as_ref().map_or_else(String::new, |n| n.name.clone()),
                    color: name.as_ref().and_then(|n| n.color.clone()),
                    icon: name.and_then(|n| n.icon),
                    open_tabs: u32::try_from(open_tabs).unwrap_or(u32::MAX),
                    id,
                }
            })
            .collect()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct Space {
    pub id: String,
    pub name: String,
    pub color: Option<String>,
    pub icon: Option<String>,
    pub is_default: bool,
    pub is_current: bool,
    pub open_tabs: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct BookmarkAdded {
    pub item_id: String,
    pub report: Option<OutboxReport>,
}

#[uniffi::export]
impl Tabs {
    #[must_use]
    pub fn spaces(&self) -> Vec<Space> {
        self.inner
            .store
            .with_tabs(|data| self.inner.spaces.list(&data.spaces, &data.open))
    }

    #[must_use]
    pub fn spaces_revision(&self) -> u64 {
        self.inner.spaces.revision.load(Ordering::Acquire)
    }

    #[must_use]
    pub fn recently_closed(&self, limit: u32) -> Vec<Tab> {
        self.inner.store.recently_closed(limit.min(MOST_CLOSED))
    }
}

#[uniffi::export]
impl History {
    pub async fn days(
        &self,
        before: Option<VisitCursor>,
        query: String,
        limit: u32,
        utc_offset_seconds: i32,
    ) -> CoreResult<HistoryDays> {
        if utc_offset_seconds.abs() > WIDEST_OFFSET_SECONDS {
            return Err(CoreError::invalid("utc offset", InvalidReason::Malformed));
        }
        let store = Arc::clone(&self.inner.store);
        let offset_ms = i64::from(utc_offset_seconds).saturating_mul(1000);
        self.inner
            .worker
            .run(move || Ok(store.history_days(before, &query, limit.min(MOST_PAGE), offset_ms)?))
            .await
    }

    pub async fn apply_legacy_removal(
        &self,
        urls: Vec<String>,
        profile_sync_id: Option<String>,
        includes_unassigned: bool,
        receipt: String,
    ) -> CoreResult<u64> {
        let store = Arc::clone(&self.inner.store);
        self.inner
            .worker
            .run(move || {
                Ok(store.apply_legacy_removal(
                    urls,
                    profile_sync_id,
                    includes_unassigned,
                    &receipt,
                )?)
            })
            .await
    }

    pub async fn delete_visits(&self, ids: Vec<i64>) -> CoreResult<u64> {
        let store = Arc::clone(&self.inner.store);
        self.inner
            .worker
            .run(move || Ok(store.delete_visits(ids)?))
            .await
    }
}

#[uniffi::export]
impl Bookmarks {
    pub async fn add(
        &self,
        url: String,
        title: String,
        space_id: Option<String>,
    ) -> CoreResult<BookmarkAdded> {
        let Some(group) = self.inner.desk.group().map(std::path::Path::to_path_buf) else {
            return Err(CoreError::invalid(
                "app group dir",
                InvalidReason::NotAllowed,
            ));
        };
        let desk = self.inner.desk.clone();
        self.inner
            .worker
            .run(move || {
                let now = now_ms();
                let item_id = outbox::enqueue(
                    &group,
                    OutboxAction::SaveBookmark {
                        url,
                        title,
                        space_id,
                    },
                    now,
                )?;
                let report = desk.ingest(now).ok();
                if report.is_none() {
                    log(LogLevel::Warn, "bookmarks.add_deferred", None);
                }
                Ok(BookmarkAdded { item_id, report })
            })
            .await
    }
}

#[uniffi::export]
impl Downloads {
    pub async fn page(
        &self,
        before: Option<DownloadCursor>,
        limit: u32,
    ) -> CoreResult<Vec<DownloadRecord>> {
        let store = Arc::clone(&self.inner.store);
        self.inner
            .worker
            .run(move || Ok(store.downloads_page(before.as_ref(), limit.min(MOST_PAGE))?))
            .await
    }
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct SettingEntry {
    pub key: SettingKey,
    pub name: String,
    pub value: SettingValue,
    pub is_explicit: bool,
}

#[derive(uniffi::Object)]
pub struct Settings {
    pub(crate) inner: Arc<Inner>,
}

#[uniffi::export]
impl Settings {
    #[must_use]
    pub fn get(&self, key: SettingKey) -> SettingValue {
        self.inner.store.setting(key)
    }

    pub fn set(&self, key: SettingKey, value: SettingValue) -> CoreResult<()> {
        Ok(self.inner.store.set_setting(key, &value)?)
    }

    #[must_use]
    pub fn all(&self) -> Vec<SettingEntry> {
        self.inner
            .store
            .all_settings()
            .into_iter()
            .map(|(key, value, is_explicit)| SettingEntry {
                key,
                name: key.key().to_owned(),
                value,
                is_explicit,
            })
            .collect()
    }
}
