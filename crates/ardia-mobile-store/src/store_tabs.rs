use std::collections::HashSet;
use std::sync::Arc;
use std::sync::atomic::Ordering;

use ardia_omnibox::safety::{clean_title, is_clean_id, is_clean_url};

use crate::{
    Delta, IncomingTab, LONGEST_TAB_STATE, OpenRequest, SharedTab, Store, StoreError, StoreEvent,
    StoreResult, Tab, TabAction, TabOrigin, TabPatch, TabSpaces, TabsData, TabsDeck, TabsOutcome,
    TabsSnapshot, check_id, check_url, history, ids, navigation, rows, tabs,
};

const LONGEST_SNAPSHOT_NAME: usize = 1024;
const LONGEST_THEME_COLOR: usize = 32;

fn clean_request(request: OpenRequest) -> StoreResult<OpenRequest> {
    check_url(&request.url)?;
    for id in [&request.after, &request.space_id, &request.pinned_key]
        .into_iter()
        .flatten()
    {
        check_id(id)?;
    }
    if let Some(received) = &request.received {
        check_id(&received.key)?;
        if let Some(device) = &received.from_device {
            check_id(device)?;
        }
    }
    Ok(OpenRequest {
        title: request.title.map(|title| clean_title(&title)),
        ..request
    })
}

fn clean_patch(patch: TabPatch) -> StoreResult<TabPatch> {
    if let Some(url) = &patch.url {
        check_url(url)?;
    }
    if let Some(pinned) = &patch.pinned_key {
        check_id(pinned)?;
    }
    let favicon_url = match patch.favicon_url {
        Some(url) if tabs::is_syncable_url(&url) && is_clean_url(&url) => Some(url),
        Some(_) => return Err(StoreError::Invalid("favicon url")),
        None => None,
    };
    let theme_color = match patch.theme_color {
        Some(color)
            if color.len() <= LONGEST_THEME_COLOR
                && color.chars().all(|c| c.is_ascii_graphic()) =>
        {
            Some(color)
        }
        Some(_) => return Err(StoreError::Invalid("theme color")),
        None => None,
    };
    let snapshot_file = match patch.snapshot_file {
        Some(name) if name.len() <= LONGEST_SNAPSHOT_NAME && is_clean_url(&name) => Some(name),
        Some(_) => return Err(StoreError::Invalid("snapshot file")),
        None => None,
    };
    Ok(TabPatch {
        title: patch.title.map(|title| clean_title(&title)),
        favicon_url,
        theme_color,
        snapshot_file,
        ..patch
    })
}
struct TabsMeta {
    selected_id: Option<String>,
    archived_count: u64,
    can_reopen: bool,
}

impl TabsMeta {
    fn from_data(data: &TabsData) -> Self {
        Self {
            selected_id: data.selected_id.clone(),
            archived_count: data.archived_count,
            can_reopen: !data.undo.is_empty(),
        }
    }
}

fn already_received(data: &TabsData, request: &OpenRequest) -> bool {
    let Some(received) = &request.received else {
        return false;
    };
    if request.origin != TabOrigin::Sent || request.is_private {
        return false;
    }
    data.received_keys.contains(&received.key)
        || data
            .open
            .iter()
            .any(|tab| tab.received_key.as_ref() == Some(&received.key))
}

impl Store {
    fn persist(&self, delta: &Delta) -> StoreResult<()> {
        if delta.put.is_empty() && delta.remove.is_empty() && !delta.clear_archived {
            return Ok(());
        }
        let put = delta.put.clone();
        let remove = delta.remove.clone();
        let clear = delta.clear_archived;
        self.db.writer().enqueue(move |tx| {
            if clear {
                let keep: Vec<String> = put.iter().map(|t| t.id.clone()).collect();
                rows::clear_archived(tx, &keep)?;
            }
            for tab in &put {
                rows::put_tab(tx, tab)?;
            }
            for id in &remove {
                rows::remove_tab(tx, id)?;
            }
            Ok(())
        })
    }

    fn commit_delta(
        &self,
        data: &TabsData,
        delta: Delta,
        opened: Option<Tab>,
        reopened: Vec<String>,
        force_changed: bool,
        spaces: Option<TabSpaces>,
    ) -> StoreResult<(TabsOutcome, bool)> {
        let changed = force_changed || !delta.is_empty() || opened.is_some() || spaces.is_some();
        self.persist(&delta)?;
        let revision = if changed {
            self.revision
                .fetch_add(1, Ordering::AcqRel)
                .saturating_add(1)
        } else {
            self.revision.load(Ordering::Acquire)
        };
        let meta = TabsMeta::from_data(data);
        Ok((
            TabsOutcome {
                revision,
                delta,
                opened,
                reopened,
                selected_id: meta.selected_id,
                archived_count: meta.archived_count,
                can_reopen: meta.can_reopen,
                spaces,
            },
            changed,
        ))
    }

    fn emit_if_changed(&self, outcome: TabsOutcome, changed: bool) -> TabsOutcome {
        if changed {
            self.emit(StoreEvent::TabsChanged {
                revision: outcome.revision,
                change: None,
            });
        }
        outcome
    }

    fn archived_from_db(&self, id: &str) -> StoreResult<Option<Tab>> {
        self.db.writer().flush()?;
        self.db.read(|conn| rows::archived_tab(conn, id))
    }

    pub fn apply(&self, action: TabAction, now: i64) -> StoreResult<TabsOutcome> {
        let restoring = match &action {
            TabAction::RestoreArchived { id } => {
                check_id(id)?;
                let cached = self
                    .tabs
                    .read()
                    .archive
                    .iter()
                    .flatten()
                    .find(|t| &t.id == id)
                    .cloned();
                match cached {
                    Some(tab) => Some(tab),
                    None => self.archived_from_db(id)?,
                }
            }
            _ => None,
        };
        let (outcome, changed) = {
            let mut data = self.tabs.write();
            let space_before = data.spaces.current.clone();
            let mut delta = Delta::default();
            let mut opened = None;
            let mut reopened = Vec::new();
            match action {
                TabAction::Open { request } => {
                    let request = clean_request(request)?;
                    if !already_received(&data, &request) {
                        opened = Some(data.open_tab(&request, now, ids::new_tab_id(), &mut delta));
                    }
                }
                TabAction::Select { id } => {
                    if let Some(id) = &id {
                        check_id(id)?;
                        if !data
                            .open
                            .iter()
                            .chain(data.privates.iter())
                            .any(|t| &t.id == id)
                        {
                            return Err(StoreError::Invalid("tab"));
                        }
                    }
                    data.select(id.as_deref(), now, &mut delta);
                }
                TabAction::Update { id, patch } => {
                    check_id(&id)?;
                    data.update(&id, &clean_patch(patch)?, &mut delta);
                }
                TabAction::Close { id } => data.close_tab(&id, now, &mut delta),
                TabAction::Archive { ids, undoable } => {
                    data.archive_tabs(&ids, undoable, now, &mut delta);
                }
                TabAction::ClosePrivate { ids } => data.close_private_tabs(&ids, &mut delta),
                TabAction::CloseAllPrivate => data.close_all_private(&mut delta),
                TabAction::CloseAll => data.close_all(now, &mut delta),
                TabAction::ForgetAll => data.forget_all(&mut delta),
                TabAction::ReopenLastClosed => reopened = data.reopen_last_closed(now, &mut delta),
                TabAction::RestoreArchived { .. } => {
                    if let Some(tab) = restoring {
                        let id = tab.id.clone();
                        if data.restore_archived(tab, now, &mut delta) {
                            reopened.push(id);
                        }
                    }
                }
                TabAction::DeleteArchived { ids } => data.delete_archived(&ids, &mut delta),
                TabAction::ClearArchive => data.clear_archive(&mut delta),
                TabAction::MoveToSpace { id, space_id } => {
                    if let Some(space) = &space_id {
                        check_id(space)?;
                    }
                    data.move_to_space(&id, space_id, &mut delta);
                }
                TabAction::MoveTabsToSpace { ids, space_id } => {
                    if let Some(space) = &space_id {
                        check_id(space)?;
                    }
                    if ids.len() > tabs::MOST_MOVED_TABS {
                        return Err(StoreError::Invalid("tab ids"));
                    }
                    data.move_tabs_to_space(&ids, space_id.as_ref(), &mut delta);
                }
                TabAction::Move { id, before } => data.move_tab(&id, before.as_deref(), &mut delta),
                TabAction::RunAutoArchive { interval, in_use } => {
                    data.run_auto_archive(interval, in_use, now, &mut delta);
                }
            }
            let spaces = (data.spaces.current != space_before).then(|| data.spaces.clone());
            self.commit_delta(&data, delta, opened, reopened, false, spaces)?
        };
        Ok(self.emit_if_changed(outcome, changed))
    }

    pub fn commit_navigation(
        &self,
        commit: navigation::NavigationCommit,
    ) -> StoreResult<navigation::NavigationOutcome> {
        check_id(&commit.tab_id)?;
        check_url(&commit.url)?;
        let commit = navigation::NavigationCommit {
            title: clean_title(&commit.title),
            favicon_url: commit
                .favicon_url
                .filter(|url| tabs::is_syncable_url(url) && is_clean_url(url)),
            ..commit
        };
        let (outcome, tab_changed, is_private, space_id) = {
            let mut data = self.tabs.write();
            let patch = TabPatch {
                url: Some(commit.url.clone()),
                title: (!commit.title.is_empty()).then(|| commit.title.clone()),
                favicon_url: commit.favicon_url.clone(),
                ..TabPatch::default()
            };
            let mut delta = Delta::default();
            let Some((changed, tab)) = data.update_live(&commit.tab_id, &patch, &mut delta) else {
                return Err(StoreError::Invalid("tab"));
            };
            let (is_private, space_id) = (tab.is_private, tab.space_id.clone());
            let (outcome, _) = self.commit_delta(&data, delta, None, Vec::new(), changed, None)?;
            (outcome, changed, is_private, space_id)
        };
        let revision = outcome.revision;
        if tab_changed {
            self.emit(StoreEvent::TabsChanged {
                revision,
                change: (!is_private).then(|| Box::new(outcome)),
            });
        }
        let (visit_id, history_change, needs_prune) = {
            let mut commits = self.commits.lock();
            let keeps_history = !is_private && history::keeps_url(&commit.url);
            let (visit, history_change) = match commits.step(&commit, keeps_history) {
                navigation::VisitStep::Record => {
                    match self.record_visit_deferred(&history::VisitInput {
                        url: commit.url.clone(),
                        title: commit.title.clone(),
                        transition: commit.transition,
                        space_id,
                        visited_ms: commit.committed_ms,
                        is_private: false,
                    })? {
                        Some((visit, change)) => (Some(visit), Some(change)),
                        None => (None, None),
                    }
                }
                navigation::VisitStep::Amend { visit, url, title } => {
                    let (updated, change) = self.amend_visit_deferred(
                        visit,
                        url.then_some(commit.url.as_str()),
                        title.then_some(commit.title.as_str()),
                    )?;
                    (Some(updated), change)
                }
                navigation::VisitStep::Nothing => (None, None),
            };
            let needs_prune = commits.remember(&commit, visit);
            let visit_id = commits
                .get(&commit.tab_id)
                .and_then(navigation::Committed::visit_id);
            (visit_id, history_change, needs_prune)
        };
        if let Some(change) = history_change {
            self.emit(StoreEvent::HistoryChanged { change });
        }
        if needs_prune {
            self.with_tabs(|data| {
                let live: HashSet<String> = data
                    .open
                    .iter()
                    .chain(data.privates.iter())
                    .map(|t| t.id.clone())
                    .collect();
                self.commits.lock().prune(&live);
            });
        }
        Ok(navigation::NavigationOutcome {
            revision,
            tab_changed,
            visit_id,
            navigation: navigation::TabNavigation {
                can_go_back: commit.can_go_back,
                can_go_forward: commit.can_go_forward,
            },
        })
    }

    #[must_use]
    pub fn navigation_of(&self, tab_id: &str) -> Option<navigation::TabNavigation> {
        self.commits.lock().get(tab_id).map(|c| c.navigation)
    }

    pub fn set_spaces(&self, spaces: TabSpaces) -> StoreResult<u64> {
        if spaces.known.len() > tabs::MOST_SPACES {
            return Err(StoreError::Invalid("spaces"));
        }
        for id in spaces
            .current
            .iter()
            .chain(spaces.default_id.iter())
            .chain(spaces.known.iter())
        {
            check_id(id)?;
        }
        let revision = {
            let mut data = self.tabs.write();
            if !data.set_spaces(spaces) {
                return Ok(self.revision.load(Ordering::Acquire));
            }
            self.revision
                .fetch_add(1, Ordering::AcqRel)
                .saturating_add(1)
        };
        self.emit(StoreEvent::TabsChanged {
            revision,
            change: None,
        });
        Ok(revision)
    }

    #[must_use]
    pub fn revision(&self) -> u64 {
        self.revision.load(Ordering::Acquire)
    }

    #[must_use]
    pub fn snapshot(&self) -> TabsSnapshot {
        let data = self.tabs.read();
        TabsSnapshot {
            revision: self.revision.load(Ordering::Acquire),
            open: data.open.clone(),
            privates: data.privates.clone(),
            selected_id: data.selected_id.clone(),
            archived_count: data.archived_count,
            can_reopen: !data.undo.is_empty(),
            spaces: data.spaces.clone(),
        }
    }

    #[must_use]
    pub fn deck(&self) -> TabsDeck {
        let data = self.tabs.read();
        TabsDeck {
            revision: self.revision.load(Ordering::Acquire),
            order: data.deck_order(),
            stack: data.stack_order().into_iter().map(|t| t.id).collect(),
            selected_id: data.selected_id.clone(),
            can_reopen: !data.undo.is_empty(),
            spaces: data.spaces.clone(),
            archived_count: data.archived_count,
        }
    }

    #[must_use]
    pub fn spaces(&self) -> TabSpaces {
        self.tabs.read().spaces.clone()
    }

    #[must_use]
    pub fn deck_order(&self) -> Vec<Tab> {
        self.tabs.read().deck_order()
    }

    #[must_use]
    pub fn stack_order(&self) -> Vec<Tab> {
        self.tabs.read().stack_order()
    }

    pub fn receive_tabs(&self, incoming: &[IncomingTab], now: i64) -> StoreResult<TabsOutcome> {
        let incoming: Vec<IncomingTab> = incoming
            .iter()
            .filter(|t| {
                is_clean_id(&t.key)
                    && is_clean_url(&t.url)
                    && t.space_id.as_deref().is_none_or(is_clean_id)
            })
            .map(|t| IncomingTab {
                title: clean_title(&t.title),
                from_device: t.from_device.clone().filter(|d| is_clean_id(d)),
                ..t.clone()
            })
            .collect();
        let keys: Vec<String> = incoming.iter().map(|t| t.key.clone()).collect();
        self.db.writer().flush()?;
        let known = self
            .db
            .read(|conn| rows::known_received_keys(conn, &keys))?;
        let (outcome, changed) = {
            let mut data = self.tabs.write();
            let mut delta = Delta::default();
            let mut make_id = ids::new_tab_id;
            let opened = data.receive_tabs(&incoming, &known, now, &mut make_id, &mut delta);
            let reopened = opened.into_iter().map(|t| t.id).collect();
            self.commit_delta(&data, delta, None, reopened, false, None)?
        };
        Ok(self.emit_if_changed(outcome, changed))
    }

    pub fn add_shared_tab(&self, shared: &SharedTab, now: i64) -> StoreResult<TabsOutcome> {
        check_id(&shared.key)?;
        check_url(&shared.url)?;
        if let Some(space) = &shared.space_id {
            check_id(space)?;
        }
        let shared = SharedTab {
            title: clean_title(&shared.title),
            ..shared.clone()
        };
        self.db.writer().flush()?;
        let key = [shared.key.clone()];
        let known: HashSet<String> = self.db.read(|conn| rows::known_received_keys(conn, &key))?;
        let (outcome, changed) = {
            let mut data = self.tabs.write();
            let mut delta = Delta::default();
            let opened = data.add_shared_tab(&shared, &known, now, ids::new_tab_id(), &mut delta);
            self.commit_delta(&data, delta, opened, Vec::new(), false, None)?
        };
        Ok(self.emit_if_changed(outcome, changed))
    }

    pub fn prune_archive(&self, now: i64) -> StoreResult<TabsOutcome> {
        self.db.writer().flush()?;
        let cutoff = now.saturating_sub(tabs::ARCHIVE_RETENTION_MS);
        let expired = self
            .db
            .read(|conn| rows::expired_archived_ids(conn, cutoff, tabs::ARCHIVE_LIMIT))?;
        self.apply(TabAction::DeleteArchived { ids: expired }, now)
    }

    pub fn archive_page(
        &self,
        before: Option<&rows::ArchiveCursor>,
        query: &str,
        space_id: Option<&str>,
        limit: u32,
    ) -> StoreResult<Vec<Tab>> {
        if let Some(space) = space_id {
            check_id(space)?;
        }
        let spaces = self.spaces();
        let space = space_id.map(|id| rows::SpaceFilter {
            id,
            unassigned: (spaces.default_id.as_deref() == Some(id))
                .then_some(spaces.known.as_slice()),
        });
        self.db.writer().flush()?;
        let words = history::search_words(query);
        self.db
            .read(|conn| rows::archive_page(conn, before, &words, space.as_ref(), limit))
    }

    pub fn reopen_closed_tab(&self, id: &str, now: i64) -> StoreResult<TabsOutcome> {
        check_id(id)?;
        let (outcome, changed) = {
            let mut data = self.tabs.write();
            let space_before = data.spaces.current.clone();
            let mut delta = Delta::default();
            let reopened = data.reopen_closed(id, now, &mut delta);
            let spaces = (data.spaces.current != space_before).then(|| data.spaces.clone());
            self.commit_delta(&data, delta, None, reopened, false, spaces)?
        };
        Ok(self.emit_if_changed(outcome, changed))
    }

    pub fn close_duplicate_tabs(&self, in_use: &[String], now: i64) -> StoreResult<TabsOutcome> {
        let (outcome, changed) = {
            let mut data = self.tabs.write();
            let mut delta = Delta::default();
            data.close_duplicates(in_use, now, &mut delta);
            self.commit_delta(&data, delta, None, Vec::new(), false, None)?
        };
        Ok(self.emit_if_changed(outcome, changed))
    }

    #[must_use]
    pub fn duplicate_tab_ids(&self, in_use: &[String]) -> Vec<String> {
        self.tabs.read().duplicate_ids(in_use)
    }

    #[must_use]
    pub fn recently_closed(&self, limit: u32) -> Vec<Tab> {
        self.tabs
            .read()
            .recently_closed(usize::try_from(limit).unwrap_or(usize::MAX))
    }

    pub fn save_tab_state(&self, id: &str, state: Vec<u8>) -> StoreResult<()> {
        check_id(id)?;
        if state.len() > LONGEST_TAB_STATE {
            return Err(StoreError::TooLarge {
                field: "tab state",
                limit: u64::try_from(LONGEST_TAB_STATE).unwrap_or(u64::MAX),
            });
        }
        {
            let data = self.tabs.read();
            if data.is_private_tab(id) || data.find(id).is_none() {
                return Ok(());
            }
        }
        let id = id.to_owned();
        let state = Arc::new(state);
        self.db
            .writer()
            .enqueue(move |tx| rows::save_state(tx, &id, Some(state.as_slice())))
    }

    pub fn load_tab_state(&self, id: &str) -> StoreResult<Option<Vec<u8>>> {
        check_id(id)?;
        if self.tabs.read().is_private_tab(id) {
            return Ok(None);
        }
        self.db.writer().flush()?;
        self.db.read(|conn| rows::load_state(conn, id))
    }
}
