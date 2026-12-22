use super::*;
use crate::ids::DownloadId;

impl Tx<'_> {
    pub(super) fn upsert_download(&mut self, download: Box<Download>) -> Result<(), ActionError> {
        let shown = self.s.downloads.get(download.id.as_str());
        if shown == Some(&*download) {
            return Ok(());
        }
        let listed = shown.is_some();
        let progress = shown.is_some_and(|shown| shown.differs_only_in_progress(&download));
        let ended = self.s.downloads.has_ended(download.id.as_str());
        if !listed
            && let Some(session) = crate::downloads::download_session(self.s, &download)
            && (ended || !crate::downloads::private_session_open(self.s, &session))
        {
            if !ended {
                Arc::make_mut(&mut self.s.downloads).end(download.id.clone());
                self.out.changes.in_memory = true;
                if download.is_active() {
                    self.out.ended_downloads.push(*download);
                }
            }
            return Ok(());
        }
        Arc::make_mut(&mut self.s.downloads).upsert(*download);
        if progress {
            self.out.changes.note_download_progress();
        } else {
            self.out.changes.note(Topics::DOWNLOADS, false);
        }
        Ok(())
    }

    pub(super) fn remove_download(&mut self, id: String) -> Result<(), ActionError> {
        let Some(row) = self.s.downloads.get(&id).cloned() else {
            return Ok(());
        };
        Arc::make_mut(&mut self.s.downloads).remove(&id);
        self.note_removed_downloads(vec![row]);
        Ok(())
    }

    pub(super) fn note_engine_downloads_listed(
        &mut self,
        listing: crate::downloads::EngineListing,
    ) -> Result<(), ActionError> {
        let crate::downloads::EngineListing {
            profile,
            through,
            heard,
        } = listing;
        let profile = profile.as_str();
        if heard.iter().any(|id| self.s.downloads.restored_unheard(id)) {
            let list = Arc::make_mut(&mut self.s.downloads);
            heard.iter().for_each(|id| list.heard(id));
            self.out.changes.in_memory = true;
        }
        let Some(through) = through else {
            return Ok(());
        };
        if self.s.downloads.moves_engine_mark(profile, through) {
            Arc::make_mut(&mut self.s.downloads).note_engine_listed(profile, through);
            self.out.changes.note(Topics::DOWNLOADS, false);
        }
        Ok(())
    }

    fn note_removed_downloads(&mut self, removed: Vec<Download>) {
        if removed.is_empty() {
            return;
        }
        self.out.changes.note(Topics::DOWNLOADS, false);
        let kept: Vec<Download> = removed.into_iter().filter(|d| !d.is_private()).collect();
        let pending = kept
            .iter()
            .filter(|d| crate::downloads::is_engine_download_id(d.id.as_str()))
            .map(|d| (d.id.to_string(), d.profile.clone().unwrap_or_default()));
        Arc::make_mut(&mut self.s.downloads)
            .engine_removals
            .extend(pending);
        self.out.removed_downloads.extend(kept);
    }

    pub(super) fn forget_engine_removals(&mut self, ids: Vec<String>) -> Result<(), ActionError> {
        if ids
            .iter()
            .any(|id| self.s.downloads.engine_removals().contains_key(id))
        {
            let list = Arc::make_mut(&mut self.s.downloads);
            ids.iter()
                .for_each(|id| drop(list.engine_removals.remove(id)));
            self.out.changes.note(Topics::DOWNLOADS, false);
        }
        Ok(())
    }

    pub(super) fn clear_downloads(&mut self, window: Option<WindowId>) -> Result<(), ActionError> {
        let shown: HashSet<DownloadId> = self
            .s
            .downloads
            .items()
            .iter()
            .filter(|d| {
                window
                    .as_ref()
                    .is_none_or(|w| crate::downloads::download_visible_in(self.s, d, w))
            })
            .map(|d| d.id.clone())
            .collect();
        let cleared: Vec<Download> = self
            .s
            .downloads
            .items()
            .iter()
            .filter(|d| !d.is_active() && shown.contains(&d.id))
            .cloned()
            .collect();
        if !cleared.is_empty() {
            Arc::make_mut(&mut self.s.downloads).clear_inactive_where(|d| shown.contains(&d.id));
        }
        self.note_removed_downloads(cleared);
        Ok(())
    }

    pub(super) fn end_private_downloads(&mut self, profile: &ProfileId) {
        let Some(session) = crate::downloads::private_session(self.s, profile) else {
            return;
        };
        if crate::downloads::private_session_open(self.s, &session) {
            return;
        }
        let ending: HashSet<DownloadId> = self
            .s
            .downloads
            .items()
            .iter()
            .filter(|d| {
                crate::downloads::download_session(self.s, d).as_deref() == Some(session.as_str())
            })
            .map(|d| d.id.clone())
            .collect();
        if ending.is_empty() {
            return;
        }
        let forgotten =
            Arc::make_mut(&mut self.s.downloads).forget_ended(|d| ending.contains(&d.id));
        self.out
            .ended_downloads
            .extend(forgotten.into_iter().filter(Download::is_active));
        self.out.changes.note(Topics::DOWNLOADS, false);
    }

    pub(super) fn record_visit(
        &mut self,
        profile: ProfileId,
        url: String,
        title: String,
        favicon: Option<String>,
    ) -> Result<(), ActionError> {
        if profile.is_incognito() {
            return Ok(());
        }
        let now = self.now;
        self.history_mut(&profile)
            .record_visit(&url, &title, favicon.as_deref(), now);
        Ok(())
    }

    pub(super) fn update_visit(
        &mut self,
        profile: ProfileId,
        url: String,
        title: String,
        favicon: Option<String>,
    ) -> Result<(), ActionError> {
        if profile.is_incognito() {
            return Ok(());
        }
        let engine = self.s.engine_profile(&profile);
        let differs = self
            .s
            .history
            .get(&engine)
            .and_then(|history| history.get(&url))
            .is_some_and(|entry| {
                (!title.is_empty() && entry.title != title)
                    || (favicon.is_some() && entry.favicon.as_deref() != favicon.as_deref())
            });
        if !differs {
            return Ok(());
        }
        self.history_mut(&profile)
            .update_visit_metadata(&url, &title, favicon.as_deref());
        Ok(())
    }

    pub(super) fn remove_history(
        &mut self,
        profile: ProfileId,
        url: String,
    ) -> Result<(), ActionError> {
        self.history_mut(&profile).remove(&url);
        super::changes::push_unique(&mut self.out.changes.history_deleted_profiles, &profile);
        self.edit_typed_redirects(&profile, |list, engine| {
            list.remove_urls(engine, std::slice::from_ref(&url))
        });
        Ok(())
    }

    pub(super) fn remove_history_pages(
        &mut self,
        profile: ProfileId,
        urls: Vec<String>,
    ) -> Result<(), ActionError> {
        let history = self.history_mut(&profile);
        for url in &urls {
            history.remove(url);
        }
        if !urls.is_empty() {
            super::changes::push_unique(&mut self.out.changes.history_deleted_profiles, &profile);
        }
        self.edit_typed_redirects(&profile, |list, engine| list.remove_urls(engine, &urls));
        Ok(())
    }

    pub(super) fn edit_typed_redirects(
        &mut self,
        profile: &ProfileId,
        edit: impl FnOnce(&mut crate::omnibox::typed_redirects::TypedRedirects, &str) -> bool,
    ) {
        let engine = self.s.engine_profile(profile);
        let mut next = (*self.s.typed_redirects).clone();
        if edit(&mut next, &engine) {
            self.s.typed_redirects = Arc::new(next);
            self.out.changes.note(Topics::TYPED_REDIRECTS, false);
        }
    }

    pub(super) fn record_typed_redirect(
        &mut self,
        profile: &ProfileId,
        visit: crate::omnibox::typed_redirects::RedirectVisit<'_>,
    ) -> Result<(), ActionError> {
        if profile.is_incognito() || !self.s.settings.command_bar_history {
            return Ok(());
        }
        self.edit_typed_redirects(profile, |list, engine| list.upsert(engine, visit));
        Ok(())
    }

    pub(super) fn replace_history(
        &mut self,
        profile: ProfileId,
        entries: Vec<crate::history::HistoryEntry>,
    ) -> Result<(), ActionError> {
        if profile.is_incognito() {
            return Ok(());
        }
        *self.history_mut(&profile) = crate::history::History::from_entries(entries);
        Ok(())
    }

    pub(super) fn clear_history(
        &mut self,
        profile: ProfileId,
        since: Option<Millis>,
        until: Millis,
    ) -> Result<(), ActionError> {
        self.history_mut(&profile)
            .remove_between(since.unwrap_or(Millis::MIN), until.saturating_add(1));
        super::changes::push_unique(&mut self.out.changes.history_deleted_profiles, &profile);
        self.edit_typed_redirects(&profile, |list, engine| {
            list.clear_between(engine, since, until)
        });
        Ok(())
    }

    pub(super) fn add_bookmark(
        &mut self,
        profile: ProfileId,
        parent: Option<BookmarkId>,
        title: String,
        url: String,
    ) -> Result<(), ActionError> {
        let now = self.now;
        let ids = self.ids;
        let tree = self.bookmarks_mut(&profile);
        let parent = parent.unwrap_or_else(|| tree.bar());
        tree.add_url(ids, &parent, None, &title, &url, now)?;
        Ok(())
    }

    pub(super) fn remove_bookmark(
        &mut self,
        profile: ProfileId,
        id: BookmarkId,
    ) -> Result<(), ActionError> {
        self.bookmarks_mut(&profile).remove(id.as_str())?;
        Ok(())
    }

    pub(super) fn move_bookmark(
        &mut self,
        profile: ProfileId,
        id: BookmarkId,
        parent: BookmarkId,
        index: Option<usize>,
    ) -> Result<(), ActionError> {
        self.check_bookmark_move_depth(&profile, std::slice::from_ref(&id), &parent)?;
        self.bookmarks_mut(&profile)
            .move_node(id.as_str(), &parent, index)?;
        Ok(())
    }

    pub(super) fn set_air_traffic(&mut self, config: AirTrafficConfig) -> Result<(), ActionError> {
        self.s.air_traffic = Arc::new(config);
        self.out.changes.note(Topics::AIR_TRAFFIC, false);
        Ok(())
    }
}
