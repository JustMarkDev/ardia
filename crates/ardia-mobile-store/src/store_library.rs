use std::path::Path;
use std::sync::atomic::Ordering;

use crate::{
    SettingKey, SettingValue, Store, StoreError, StoreEvent, StoreResult, TabsData, bookmarks,
    check_id, downloads, history, legacy, outbox, rows, settings,
};

const MOST_LISTED_CHANGES: usize = 1000;
const LEGACY_REMOVAL_PREFIX: &str = "legacy.expo.removal.";
const RECEIPT_LENGTH: usize = 64;

fn is_removal_receipt(receipt: &str) -> bool {
    receipt.len() == RECEIPT_LENGTH
        && receipt
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

impl Store {
    fn alloc_visit_id(&self) -> i64 {
        self.next_visit_id
            .fetch_add(1, Ordering::Relaxed)
            .saturating_add(1)
    }

    pub(crate) fn record_visit_deferred(
        &self,
        visit: &history::VisitInput,
    ) -> StoreResult<Option<(history::Visit, history::HistoryChange)>> {
        if visit.is_private || !history::keeps_url(&visit.url) {
            return Ok(None);
        }
        if let Some(space) = &visit.space_id {
            check_id(space)?;
        }
        let id = self.alloc_visit_id();
        let Some(recorded) = history::build_visit(id, visit) else {
            return Ok(None);
        };
        let to_store = recorded.clone();
        self.db
            .writer()
            .enqueue(move |tx| history::insert_visit(tx, &to_store))?;
        let change = history::HistoryChange::Added {
            visit: recorded.clone(),
        };
        Ok(Some((recorded, change)))
    }

    pub(crate) fn amend_visit_deferred(
        &self,
        mut visit: history::Visit,
        url: Option<&str>,
        title: Option<&str>,
    ) -> StoreResult<(history::Visit, Option<history::HistoryChange>)> {
        let next_url = url
            .map(history::stored_text)
            .filter(|u| history::keeps_url(u))
            .map(str::to_owned);
        let next_title = title.map(history::stored_title).filter(|t| !t.is_empty());
        if next_url.is_none() && next_title.is_none() {
            return Ok((visit, None));
        }
        let previous_url = visit.url.clone();
        if let Some(ref u) = next_url {
            visit.url.clone_from(u);
        }
        if let Some(ref t) = next_title {
            visit.title.clone_from(t);
        }
        let id = visit.id;
        self.db.writer().enqueue(move |tx| {
            history::update_visit(tx, id, next_url.as_deref(), next_title.as_deref())
        })?;
        let change = history::HistoryChange::Amended {
            visit: visit.clone(),
            previous_url,
        };
        Ok((visit, Some(change)))
    }

    pub fn record_visit(&self, visit: &history::VisitInput) -> StoreResult<Option<history::Visit>> {
        if visit.is_private || !history::keeps_url(&visit.url) {
            return Ok(None);
        }
        if let Some(space) = &visit.space_id {
            check_id(space)?;
        }
        let id = self.alloc_visit_id();
        let Some(recorded) = history::build_visit(id, visit) else {
            return Ok(None);
        };
        let to_store = recorded.clone();
        self.db
            .write(move |tx| history::insert_visit(tx, &to_store))?;
        self.emit(StoreEvent::HistoryChanged {
            change: history::HistoryChange::Added {
                visit: recorded.clone(),
            },
        });
        Ok(Some(recorded))
    }

    pub fn amend_visit(
        &self,
        id: i64,
        url: Option<String>,
        title: Option<String>,
    ) -> StoreResult<bool> {
        let previous = self
            .db
            .write(move |tx| history::amend(tx, id, url.as_deref(), title.as_deref()))?;
        let Some(previous_url) = previous else {
            return Ok(false);
        };
        self.db.writer().flush()?;
        let change = match self.db.read(|conn| history::by_id(conn, id))? {
            Some(visit) => history::HistoryChange::Amended {
                visit,
                previous_url,
            },
            None => history::HistoryChange::Reset,
        };
        self.emit(StoreEvent::HistoryChanged { change });
        Ok(true)
    }

    pub fn history_page(
        &self,
        before: Option<history::VisitCursor>,
        query: &str,
        limit: u32,
    ) -> StoreResult<Vec<history::Visit>> {
        self.db.writer().flush()?;
        let words = history::search_words(query);
        self.db
            .read(|conn| history::page(conn, before, &words, limit))
    }

    pub fn history_days(
        &self,
        before: Option<history::VisitCursor>,
        query: &str,
        limit: u32,
        utc_offset_ms: i64,
    ) -> StoreResult<history::HistoryDays> {
        let visits = self.history_page(before, query, limit)?;
        let full = limit > 0 && visits.len() >= usize::try_from(limit).unwrap_or(usize::MAX);
        Ok(history::group_by_day(visits, utc_offset_ms, full))
    }

    pub fn delete_visits(&self, ids: Vec<i64>) -> StoreResult<u64> {
        let removed = self.db.write(move |tx| history::delete_visits(tx, &ids))?;
        let count = u64::try_from(removed.len()).unwrap_or(u64::MAX);
        if !removed.is_empty() {
            self.emit(StoreEvent::HistoryChanged {
                change: history::HistoryChange::RemovedVisits { ids: removed },
            });
        }
        Ok(count)
    }

    pub fn history_summary(&self, limit: u32) -> StoreResult<Vec<history::HistoryRow>> {
        self.db.writer().flush()?;
        self.db.read(|conn| history::summary(conn, limit))
    }

    pub fn history_summary_of(&self, url: &str) -> StoreResult<Option<history::HistoryRow>> {
        self.db.writer().flush()?;
        self.db.read(|conn| history::summary_of(conn, url))
    }

    pub fn delete_history_urls(
        &self,
        urls: Vec<String>,
        space: Option<Option<String>>,
    ) -> StoreResult<u64> {
        let change = if space.is_none() && urls.len() <= MOST_LISTED_CHANGES {
            history::HistoryChange::RemovedUrls { urls: urls.clone() }
        } else {
            history::HistoryChange::Reset
        };
        let removed = self.db.write(move |tx| {
            history::delete_urls(tx, &urls, space.as_ref().map(Option::as_deref))
        })?;
        self.emit(StoreEvent::HistoryChanged { change });
        Ok(removed)
    }

    pub fn apply_legacy_removal(
        &self,
        urls: Vec<String>,
        profile_sync_id: Option<String>,
        includes_unassigned: bool,
        receipt: &str,
    ) -> StoreResult<u64> {
        if !is_removal_receipt(receipt) {
            return Err(StoreError::Invalid("legacy removal receipt"));
        }
        let key = format!("{LEGACY_REMOVAL_PREFIX}{receipt}");
        let change = if profile_sync_id.is_none() && urls.len() <= MOST_LISTED_CHANGES {
            history::HistoryChange::RemovedUrls { urls: urls.clone() }
        } else {
            history::HistoryChange::Reset
        };
        let removed = self.db.write(move |tx| {
            if settings::read_meta(tx, &key)?.is_some() {
                return Ok(0);
            }
            let mut removed =
                history::delete_urls(tx, &urls, profile_sync_id.as_deref().map(Some))?;
            if includes_unassigned && profile_sync_id.is_some() {
                removed = removed.saturating_add(history::delete_urls(tx, &urls, Some(None))?);
            }
            settings::write_meta(tx, &key, &removed.to_string())?;
            Ok(removed)
        })?;
        if removed > 0 {
            self.emit(StoreEvent::HistoryChanged { change });
        }
        Ok(removed)
    }

    pub fn delete_history_range(&self, from_ms: i64, to_ms: i64) -> StoreResult<u64> {
        let removed = self
            .db
            .write(move |tx| history::delete_range(tx, from_ms, to_ms))?;
        self.emit(StoreEvent::HistoryChanged {
            change: history::HistoryChange::RemovedRange { from_ms, to_ms },
        });
        Ok(removed)
    }

    pub fn clear_history(&self) -> StoreResult<u64> {
        let removed = self.db.write(history::delete_all)?;
        self.emit(StoreEvent::HistoryChanged {
            change: history::HistoryChange::Reset,
        });
        Ok(removed)
    }

    pub fn prune_history(&self, now: i64) -> StoreResult<u64> {
        let cutoff = now.saturating_sub(history::HISTORY_RETENTION_MS);
        let removed = self.db.write(move |tx| history::prune_before(tx, cutoff))?;
        if removed > 0 {
            self.emit(StoreEvent::HistoryChanged {
                change: history::HistoryChange::RemovedRange {
                    from_ms: i64::MIN,
                    to_ms: cutoff,
                },
            });
        }
        Ok(removed)
    }

    pub fn for_each_shown_page(&self, mut show: impl FnMut(&str, Option<&str>)) -> StoreResult<()> {
        self.flush()?;
        self.db.read(|conn| {
            let mut statement = conn.prepare_cached(
                "SELECT url, favicon_url FROM tabs \
                 UNION ALL SELECT DISTINCT url, NULL FROM visits \
                 UNION ALL SELECT url, NULL FROM bookmarks WHERE url IS NOT NULL \
                 UNION ALL SELECT url, NULL FROM reading_list",
            )?;
            let mut rows = statement.query([])?;
            while let Some(row) = rows.next()? {
                let icon: Option<String> = row.get(1)?;
                show(&row.get::<_, String>(0)?, icon.as_deref());
            }
            Ok(())
        })
    }

    pub fn replace_bookmarks(
        &self,
        space_id: Option<String>,
        items: Vec<bookmarks::Bookmark>,
    ) -> StoreResult<u64> {
        if let Some(space) = &space_id {
            check_id(space)?;
        }
        let stored = self
            .db
            .write(move |tx| bookmarks::replace_space(tx, space_id.as_deref(), &items))?;
        self.emit(StoreEvent::BookmarksChanged);
        Ok(stored)
    }

    pub fn bookmark_children(
        &self,
        space_id: Option<&str>,
        parent_id: Option<&str>,
    ) -> StoreResult<Vec<bookmarks::Bookmark>> {
        self.db
            .read(|conn| bookmarks::children(conn, space_id, parent_id))
    }

    pub fn search_bookmarks(
        &self,
        query: &str,
        limit: u32,
    ) -> StoreResult<Vec<bookmarks::Bookmark>> {
        self.db.read(|conn| bookmarks::search(conn, query, limit))
    }

    pub fn bookmark_urls(&self, limit: u32) -> StoreResult<Vec<(String, String)>> {
        self.db.read(|conn| bookmarks::all_urls(conn, limit))
    }

    pub fn put_download(
        &self,
        record: &downloads::DownloadRecord,
    ) -> StoreResult<downloads::DownloadRecord> {
        let record = record.clone();
        let stored = self.db.write(move |tx| downloads::put(tx, &record))?;
        self.emit(StoreEvent::DownloadsChanged {
            change: downloads::DownloadsChange::Put {
                record: stored.clone(),
            },
        });
        Ok(stored)
    }

    pub fn downloads(&self, limit: u32) -> StoreResult<Vec<downloads::DownloadRecord>> {
        self.db.writer().flush()?;
        self.db.read(|conn| downloads::list(conn, limit))
    }

    pub fn downloads_page(
        &self,
        before: Option<&downloads::DownloadCursor>,
        limit: u32,
    ) -> StoreResult<Vec<downloads::DownloadRecord>> {
        self.db.writer().flush()?;
        self.db.read(|conn| downloads::page(conn, before, limit))
    }

    pub fn remove_downloads(&self, ids: Vec<String>) -> StoreResult<u64> {
        let listed = ids.clone();
        let removed = self.db.write(move |tx| downloads::remove(tx, &ids))?;
        self.emit(StoreEvent::DownloadsChanged {
            change: downloads::DownloadsChange::Removed { ids: listed },
        });
        Ok(removed)
    }

    #[must_use]
    pub fn setting(&self, key: SettingKey) -> SettingValue {
        self.settings.read().get(key)
    }

    #[must_use]
    pub fn all_settings(&self) -> Vec<(SettingKey, SettingValue, bool)> {
        self.settings.read().all()
    }

    pub fn set_setting(&self, key: SettingKey, value: &SettingValue) -> StoreResult<()> {
        self.update_setting(key, |_| Ok((Some(value.clone()), ())))
    }

    pub fn update_setting<T>(
        &self,
        key: SettingKey,
        change: impl FnOnce(&settings::Settings) -> StoreResult<(Option<SettingValue>, T)>,
    ) -> StoreResult<T> {
        let out = {
            let mut settings = self.settings.write();
            let (next, out) = change(&settings)?;
            let Some(next) = next else {
                return Ok(out);
            };
            let before = settings.get(key);
            let was_explicit = settings.is_explicit(key);
            let stored = settings.set(key, &next)?;
            if settings.get(key) == before && was_explicit == stored.is_some() {
                return Ok(out);
            }
            self.db
                .writer()
                .enqueue(move |tx| settings::write_setting(tx, key, stored.as_deref()))?;
            out
        };
        self.emit(StoreEvent::SettingsChanged { keys: vec![key] });
        Ok(out)
    }

    pub fn outbox_was_applied(&self, id: &str) -> StoreResult<bool> {
        self.db.writer().flush()?;
        self.db.read(|conn| outbox::was_applied(conn, id))
    }

    pub fn outbox_mark_applied(&self, id: &str, now: i64) -> StoreResult<()> {
        let id = id.to_owned();
        self.db.write(move |tx| outbox::mark_applied(tx, &id, now))
    }

    pub fn import_legacy(&self, source: &Path, now: i64) -> StoreResult<legacy::ImportOutcome> {
        self.db.writer().flush()?;
        let result = legacy::import(&self.db, source, &self.data_dir, now);
        if let Ok((max_visit_id, received)) = self
            .db
            .read(|conn| Ok((history::max_id(conn)?, rows::received_receipts(conn)?)))
        {
            self.next_visit_id
                .fetch_max(max_visit_id, Ordering::Relaxed);
            if !received.is_empty() {
                self.tabs.write().received_keys.extend(received);
            }
        }
        let outcome = result?;
        if let legacy::ImportOutcome::Imported(_) = &outcome {
            let (open, archived, received, loaded) = self.db.read(|conn| {
                Ok((
                    rows::open_tabs(conn)?,
                    rows::archived_count(conn)?,
                    rows::received_receipts(conn)?,
                    settings::load(conn)?,
                ))
            })?;
            let revision = {
                let mut data = self.tabs.write();
                let privates = std::mem::take(&mut data.privates);
                let spaces = data.spaces.clone();
                let selected_private = data
                    .selected_id
                    .clone()
                    .filter(|id| privates.iter().any(|t| &t.id == id));
                let mut fresh = TabsData::launch(open, archived);
                fresh.received_keys.extend(received);
                fresh.privates = privates;
                fresh.set_spaces(spaces);
                if selected_private.is_some() {
                    fresh.selected_id = selected_private;
                }
                *data = fresh;
                self.revision
                    .fetch_add(1, Ordering::AcqRel)
                    .saturating_add(1)
            };
            *self.settings.write() = loaded;
            self.emit(StoreEvent::TabsChanged {
                revision,
                change: None,
            });
            self.emit(StoreEvent::HistoryChanged {
                change: history::HistoryChange::Reset,
            });
            self.emit(StoreEvent::SettingsChanged {
                keys: SettingKey::ALL.to_vec(),
            });
        }
        Ok(outcome)
    }
}
