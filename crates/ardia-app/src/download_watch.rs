use std::path::{Path, PathBuf};

use ardia_engine::{DownloadItem, EngineTabId, Services, TabInfo};
use ardia_state::actions::Action;
use ardia_state::downloads::{Download, DownloadList};
use ardia_state::windows::{Popover, WindowKind};
use ardia_state::{BrowserState, WindowId};
use serde_json::Value;

use crate::coordinator::AppCoordinator;
use crate::counted::Counted;
use crate::events_pump::state_download;

pub const SCRATCH_DOWNLOADS: &str = "Downloads";

pub fn unreached_new_download(
    seen_before: bool,
    download: &ardia_state::downloads::Download,
    state: &ardia_state::BrowserState,
) -> Option<&'static str> {
    if seen_before || download.state != ardia_state::downloads::DownloadState::Downloading {
        return None;
    }
    let Some(listed) = state.downloads.get(download.id.as_str()) else {
        return download
            .is_private()
            .then_some("private_downloads_dropped_at_start");
    };
    let shown = state
        .windows
        .keys()
        .any(|window| ardia_state::downloads::download_visible_in(state, listed, window));
    (!shown).then_some("downloads_started_in_no_window")
}

pub fn scratch_download_folder(
    scratch: bool,
    data_dir: Option<&Path>,
    home: Option<&Path>,
    current: &str,
) -> Option<PathBuf> {
    let data_dir = data_dir.filter(|_| scratch)?;
    let target = data_dir.join(SCRATCH_DOWNLOADS);
    if Path::new(current) == target {
        return None;
    }
    let users = home.map(|home| home.join("Downloads"));
    let unset = current.trim().is_empty();
    let in_users = users
        .as_ref()
        .is_some_and(|users| Path::new(current).starts_with(users));
    (unset || in_users).then_some(target)
}

pub fn downloads_panel_opens_for(
    state: &BrowserState,
    before: Option<&Download>,
    incoming: &Download,
) -> Option<(WindowId, bool)> {
    let listed = state.downloads.get(incoming.id.as_str())?;
    let held = ardia_ui::popovers::downloads::awaits_keep(incoming)
        && !before.is_some_and(ardia_ui::popovers::downloads::awaits_keep);
    if before.is_some() && !held {
        return None;
    }
    let window = state.focus_order.iter().find(|window| {
        state
            .window(window.as_str())
            .is_some_and(|w| w.kind != WindowKind::LittleArdia)
    })?;
    let chrome = &state.window(window.as_str())?.chrome;
    if chrome.popover.is_some()
        || !ardia_state::downloads::download_visible_in(state, listed, window)
    {
        return None;
    }
    Some((window.clone(), held))
}

pub fn downloads_shown(state: &BrowserState) -> std::collections::HashSet<(String, bool)> {
    let mut shown = std::collections::HashSet::new();
    for (id, window) in state.windows.iter() {
        if window.chrome.popover == Some(Popover::Downloads) {
            shown.insert((id.to_string(), false));
        }
        if state.active_tab(id.as_str()).is_some_and(|tab| {
            matches!(
                ardia_ui::InternalPage::of(&tab.url),
                Some(ardia_ui::InternalPage::Downloads)
            )
        }) {
            shown.insert((id.to_string(), true));
        }
    }
    shown
}

pub fn closes_little_on_download(
    kind: WindowKind,
    tabs_in_window: usize,
    other_windows: usize,
    info: &TabInfo,
) -> bool {
    kind == WindowKind::LittleArdia
        && tabs_in_window == 1
        && other_windows > 0
        && !info.closed
        && (info.committed_url.is_empty() || info.committed_url == "about:blank")
}

pub fn listed_items(answer: &Value) -> Vec<DownloadItem> {
    answer
        .get("downloads")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|row| row.is_object())
        .filter_map(|row| serde_json::from_value::<DownloadItem>(row.clone()).ok())
        .filter(|item| !item.id.is_empty())
        .collect()
}

async fn keep_downloads_in(
    engine: &dyn ardia_engine::BrowserEngine,
    dir: &str,
    data_dir: Option<&Path>,
) {
    let current = match Services::new(engine, dir).downloads().settings().await {
        Ok(settings) => settings
            .get("folder")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned(),
        Err(problem) => {
            log::warn!("a scratch profile's download folder wasn't read: {problem}");
            return;
        }
    };
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let Some(target) = scratch_download_folder(true, data_dir, home.as_deref(), &current) else {
        return;
    };
    if let Err(problem) = std::fs::create_dir_all(&target) {
        log::warn!("the scratch download folder wasn't made: {problem}");
        return;
    }
    let folder = target.to_string_lossy().into_owned();
    if let Err(problem) = Services::new(engine, dir)
        .downloads()
        .set_settings(Some(&folder), None)
        .await
    {
        log::warn!("a scratch profile's download folder wasn't set: {problem}");
    }
}

impl AppCoordinator {
    pub(crate) fn engine_download_changed(&self, profile: Option<String>, item: DownloadItem) {
        self.engine_download_seen(profile, item, false);
    }

    pub(crate) fn engine_download_removed(&self, id: String) {
        self.dispatch_quietly(Action::RemoveDownload { id });
        self.note_downloads_without_windows();
    }

    fn engine_download_listed(&self, profile: Option<String>, item: DownloadItem) {
        self.engine_download_seen(profile, item, true);
    }

    fn engine_download_seen(&self, profile: Option<String>, item: DownloadItem, listed: bool) {
        crate::app_icon_choice::reclaim_dock_tile();
        let engine_path = item.path.clone();
        let item = self.note_download_item(item);
        let moved_by_mover = item.path != engine_path;
        let mut download = state_download(profile, &item);
        let before = self.store().snapshot();
        let shown = before.downloads.get(&item.id).cloned();
        if let Some(saved) = shown
            .as_ref()
            .filter(|saved| keeps_saved_destination(saved, &download, moved_by_mover))
        {
            download.path.clone_from(&saved.path);
            download.filename.clone_from(&saved.filename);
        }
        let seen_before = shown.is_some() || before.downloads.has_ended(&item.id);
        self.open_if_done(&download, !listed && !seen_before);
        self.note_downloaded_file(shown.as_ref(), &mut download);
        self.dispatch_quietly(Action::UpsertDownload {
            download: Box::new(download.clone()),
        });
        if let Some(counter) =
            unreached_new_download(seen_before, &download, &self.store().snapshot())
        {
            ardia_telemetry::counts::count(counter);
        }
        if !listed {
            self.open_downloads_panel_for(shown.as_ref(), &download);
        }
        crate::library_actions::note_download_progress(
            shown.as_ref(),
            self.store().snapshot().downloads.get(&item.id),
        );
        self.note_download_for_hooks(&download);
        self.note_downloads_without_windows();
    }

    pub(crate) fn close_little_page_that_became_download(&self, engine_tab: EngineTabId) {
        let Some(tab) = self.state_tab(engine_tab) else {
            return;
        };
        let state = self.store().snapshot();
        let Some(listed) = state.tab(tab.as_str()) else {
            return;
        };
        let Some(kind) = state.window(listed.window_id.as_str()).map(|w| w.kind) else {
            return;
        };
        let tabs = state
            .tabs
            .values()
            .filter(|other| other.window_id == listed.window_id)
            .count();
        let others = state
            .windows
            .values()
            .filter(|other| other.kind != WindowKind::LittleArdia)
            .count();
        let Some(engine) = self.engine() else {
            return;
        };
        let Ok(info) = engine.tab_info(engine_tab) else {
            return;
        };
        if !closes_little_on_download(kind, tabs, others, &info) {
            return;
        }
        ardia_telemetry::counts::count("little_ardia_download_closed_window");
        self.dispatch_quietly(Action::CloseTabs {
            tabs: vec![tab],
            last_closes_window: true,
        });
    }

    pub(crate) fn open_downloads_panel_for(&self, before: Option<&Download>, incoming: &Download) {
        let state = self.store().snapshot();
        let Some((window, held)) = downloads_panel_opens_for(&state, before, incoming) else {
            return;
        };
        let consent = crate::counted::token();
        let opened = self.dispatch_quietly(Action::SetPopover {
            window,
            popover: Some(Popover::Downloads),
        });
        if opened.is_some() && held {
            ardia_telemetry::counts::add_for(consent.as_ref(), "downloads_panel_held_opens", 1);
        }
    }

    pub(crate) fn watch_engine_downloads(&self) {
        let state = self.store.snapshot();
        self.relist_when_downloads_open(&state);
        let needs_check = {
            let bridge = self.bridge.lock();
            !bridge.downloads_relist_pending.is_empty()
                || state.profile_order.iter().any(|profile| {
                    !profile.is_incognito()
                        && bridge.profiles.engine_of(profile).is_some()
                        && bridge
                            .profile_paths
                            .get(profile)
                            .is_none_or(|dir| !bridge.downloads_watched.contains(dir))
                })
        };
        if !needs_check {
            return;
        }
        for profile in state.profile_order.iter() {
            if profile.is_incognito() || self.engine_profile(profile).is_none() {
                continue;
            }
            let (Some(engine), Some(dir)) = (self.engine(), self.service_profile_dir(profile))
            else {
                continue;
            };
            let retry = self.bridge.lock().downloads_relist_pending.remove(&dir);
            if let Some(retry) = retry {
                retry.run(|()| self.list_engine_downloads(engine, dir, false));
            } else if self.bridge.lock().downloads_watched.insert(dir.clone()) {
                self.list_engine_downloads(engine, dir, true);
            }
        }
    }

    fn relist_when_downloads_open(&self, state: &BrowserState) {
        let shown = downloads_shown(state);
        let opened = {
            let mut bridge = self.bridge.lock();
            if bridge.downloads_watched.is_empty() {
                return;
            }
            let opened = shown
                .iter()
                .any(|surface| !bridge.downloads_shown.contains(surface));
            bridge.downloads_shown = shown;
            opened
        };
        if opened {
            ardia_telemetry::counts::count("downloads_relisted_on_open");
            self.relist_engine_downloads();
        }
    }

    pub(crate) fn relist_engine_downloads(&self) {
        let mut bridge = self.bridge.lock();
        let watched = bridge.downloads_watched.clone();
        bridge
            .downloads_relist_pending
            .extend(watched.into_iter().map(|dir| (dir, Counted::new(()))));
    }

    fn list_engine_downloads(
        &self,
        engine: std::sync::Arc<dyn ardia_engine::BrowserEngine>,
        dir: String,
        first: bool,
    ) {
        let scratch = first && self.config().scratch;
        let data_dir = self.config().data_dir.clone();
        let me = self.weak();
        self.spawn(async move {
            if scratch {
                keep_downloads_in(engine.as_ref(), &dir, data_dir.as_deref()).await;
            }
            let Some(before) = me
                .upgrade()
                .map(|app| app.store().snapshot().downloads.clone())
            else {
                return;
            };
            let answer = Services::new(engine.as_ref(), &dir)
                .downloads()
                .list()
                .await;
            let Some(me) = me.upgrade() else {
                return;
            };
            match answer {
                Ok(answer) => {
                    let after = me.store().snapshot().downloads.clone();
                    let items = listed_items(&answer);
                    let through = listed_through(&answer, &items);
                    let listed_ids: std::collections::HashSet<String> =
                        items.iter().map(|item| item.id.clone()).collect();
                    let known: std::collections::HashMap<&str, &Download> = after
                        .items()
                        .iter()
                        .filter(|_| !first)
                        .map(|row| (row.id.as_str(), row))
                        .collect();
                    let (mut added, mut hidden) = (0, 0);
                    for item in items.into_iter().rev() {
                        let download = state_download(Some(dir.clone()), &item);
                        if known
                            .get(item.id.as_str())
                            .is_some_and(|row| relisted_unchanged(row, &download))
                        {
                            continue;
                        }
                        if !std::sync::Arc::ptr_eq(&before, &after)
                            && changed_during_list(&before, &after, &item.id)
                        {
                            continue;
                        }
                        let shown = me.store().snapshot().downloads.clone();
                        if !shown.adopts_from_engine(&download) {
                            hidden += 1;
                            continue;
                        }
                        if !first && !relisted_still_applies(&shown, &item) {
                            continue;
                        }
                        if shown.get(&item.id).is_none() {
                            added += 1;
                        }
                        me.engine_download_listed(Some(dir.clone()), item);
                    }
                    ardia_telemetry::counts::add("downloads_listed_from_engine_history", added);
                    ardia_telemetry::counts::add("downloads_hidden_from_engine_history", hidden);
                    if through.is_some() {
                        me.retry_engine_removals(&dir, &listed_ids, &before);
                    }
                    me.dispatch_quietly(Action::NoteEngineDownloadsListed(
                        ardia_state::downloads::EngineListing {
                            profile: dir,
                            through,
                            heard: listed_ids.into_iter().collect(),
                        },
                    ));
                }
                Err(problem) => {
                    log::warn!("the engine's downloads weren't listed: {problem}");
                    let mut bridge = me.bridge.lock();
                    if first {
                        bridge.downloads_watched.remove(&dir);
                    } else {
                        bridge
                            .downloads_relist_pending
                            .entry(dir)
                            .or_insert_with(|| Counted::new(()));
                    }
                }
            }
        });
    }
}

impl AppCoordinator {
    fn retry_engine_removals(
        &self,
        dir: &str,
        listed: &std::collections::HashSet<String>,
        asked: &DownloadList,
    ) {
        let folder = ardia_state::downloads::profile_folder_of(dir);
        let snapshot = self.store().snapshot();
        let (held, gone): (Vec<_>, Vec<_>) = snapshot
            .downloads
            .engine_removals()
            .iter()
            .filter(|(_, profile)| ardia_state::downloads::profile_folder_of(profile) == folder)
            .map(|(id, profile)| (id.clone(), profile.clone()))
            .partition(|(id, _)| listed.contains(id));
        for (id, profile) in held {
            self.remove_from_engine(&profile, &id);
        }
        let gone: Vec<_> = gone
            .into_iter()
            .filter(|(id, profile)| asked.engine_removals().get(id) == Some(profile))
            .collect();
        if !gone.is_empty() {
            let ids = gone.into_iter().map(|(id, _)| id).collect();
            self.dispatch_quietly(Action::ForgetEngineRemovals { ids });
        }
    }
}

pub fn listed_through(answer: &Value, items: &[DownloadItem]) -> Option<f64> {
    if answer.get("historyLoaded").and_then(Value::as_bool) != Some(true) {
        return None;
    }
    items
        .iter()
        .filter(|item| !item.off_the_record && item.state != "downloading")
        .map(|item| item.start_time)
        .filter(|start| start.is_finite() && *start > 0.0)
        .reduce(f64::max)
        .or(Some(0.0))
}

fn keeps_saved_destination(saved: &Download, listed: &Download, moved_by_mover: bool) -> bool {
    !moved_by_mover
        && !saved.is_active()
        && !listed.is_active()
        && !saved.path.is_empty()
        && saved.path != listed.path
}

fn relisted_unchanged(row: &Download, listed: &Download) -> bool {
    if row.is_active() || row.state != listed.state {
        return false;
    }
    let mut same = listed.clone();
    if keeps_saved_destination(row, listed, false) {
        same.path.clone_from(&row.path);
        same.filename.clone_from(&row.filename);
    }
    same.file.clone_from(&row.file);
    same.extra.clone_from(&row.extra);
    same == *row
}

fn changed_during_list(before: &DownloadList, after: &DownloadList, id: &str) -> bool {
    before.get(id) != after.get(id)
        || before.was_removed(id) != after.was_removed(id)
        || before.has_ended(id) != after.has_ended(id)
}

fn relisted_still_applies(downloads: &DownloadList, item: &DownloadItem) -> bool {
    let listed_active = ardia_state::downloads::DownloadState::from_key(&item.state)
        == Some(ardia_state::downloads::DownloadState::Downloading);
    match downloads.get(&item.id) {
        Some(row) => row.is_active() || !listed_active || downloads.restored_unheard(&item.id),
        None => !downloads.was_removed(&item.id) && !downloads.has_ended(&item.id),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn panel_app() -> (std::sync::Arc<AppCoordinator>, WindowId, String) {
        let store = std::sync::Arc::new(crate::test_fixtures::fresh_store(
            ardia_state::ids::IdGen::with_launch("downloads-panel"),
        ));
        let engine: std::sync::Arc<dyn ardia_engine::BrowserEngine> =
            std::sync::Arc::new(ardia_engine::MockBrowserEngine::started());
        let app = AppCoordinator::new(store, engine, crate::CoordinatorConfig::default());
        app.start();
        app.pump();
        let window = app.focused_window().expect("a window");
        app.dispatch_action(Action::FocusWindow {
            window: window.clone(),
        })
        .expect("focused");
        let state = app.store().snapshot();
        let profile =
            state.engine_profile(&state.window(window.as_str()).expect("window").profile_id);
        (app, window, profile)
    }

    fn row(id: &str, profile: &str, extra: Value) -> Download {
        let mut fields = json!({
            "id": id,
            "url": format!("https://dl.example/{id}"),
            "filename": id,
            "path": format!("/tmp/{id}"),
            "state": "downloading",
            "received": 0,
            "total": 1,
            "profile": profile,
        });
        if let (Some(fields), Some(extra)) = (fields.as_object_mut(), extra.as_object()) {
            fields.extend(extra.clone());
        }
        serde_json::from_value(fields).expect("a download row")
    }

    fn see(app: &AppCoordinator, download: Download) {
        let before = app
            .store()
            .snapshot()
            .downloads
            .get(download.id.as_str())
            .cloned();
        app.dispatch_action(Action::UpsertDownload {
            download: Box::new(download.clone()),
        })
        .expect("listed");
        app.open_downloads_panel_for(before.as_ref(), &download);
    }

    fn popover(app: &AppCoordinator, window: &WindowId) -> Option<Popover> {
        app.store()
            .snapshot()
            .window(window.as_str())
            .and_then(|w| w.chrome.popover.clone())
    }

    fn set_popover(app: &AppCoordinator, window: &WindowId, popover: Option<Popover>) {
        app.dispatch_action(Action::SetPopover {
            window: window.clone(),
            popover,
        })
        .expect("set");
    }

    #[test]
    fn a_new_download_opens_the_downloads_panel_and_an_update_doesnt_reopen_it() {
        let (app, window, profile) = panel_app();
        see(&app, row("one", &profile, json!({})));
        assert_eq!(popover(&app, &window), Some(Popover::Downloads));
        set_popover(&app, &window, None);
        see(&app, row("two", &profile, json!({})));
        assert_eq!(
            popover(&app, &window),
            Some(Popover::Downloads),
            "the second download opens it again"
        );
        set_popover(&app, &window, None);
        see(&app, row("one", &profile, json!({ "state": "finished" })));
        assert_eq!(app.store().snapshot().downloads.items().len(), 2);
        assert_eq!(
            popover(&app, &window),
            None,
            "an update to a listed download doesn't reopen it"
        );
    }

    #[test]
    fn the_downloads_panel_skips_a_focused_little_ardia_window() {
        let (app, window, profile) = panel_app();
        let little = app
            .dispatch_action(Action::OpenWindow {
                kind: WindowKind::LittleArdia,
                profile: None,
                url: Some("https://dl.example/file.pdf".into()),
                frame: None,
            })
            .ok()
            .and_then(|outcome| outcome.window)
            .expect("Little Ardia");
        app.dispatch_action(Action::FocusWindow {
            window: little.clone(),
        })
        .expect("focused");
        see(&app, row("one", &profile, json!({})));
        assert_eq!(popover(&app, &little), None);
        assert_eq!(popover(&app, &window), Some(Popover::Downloads));
    }

    #[test]
    fn a_lone_blank_little_ardia_tab_closes_when_its_navigation_becomes_a_download() {
        let blank = TabInfo::default();
        let loaded = TabInfo {
            committed_url: "https://page.example/".into(),
            ..TabInfo::default()
        };
        let little = WindowKind::LittleArdia;
        assert!(closes_little_on_download(little, 1, 1, &blank));
        assert!(!closes_little_on_download(little, 1, 1, &loaded));
        assert!(!closes_little_on_download(little, 2, 1, &blank));
        assert!(!closes_little_on_download(little, 1, 0, &blank));
        assert!(!closes_little_on_download(WindowKind::Main, 1, 1, &blank));
    }

    #[test]
    fn a_download_held_for_keep_or_discard_opens_the_panel_once() {
        let _sharing = crate::telemetry::test_client::start(true);
        let on = ardia_telemetry::consent_now();
        let _ = ardia_telemetry::counts::take(on.as_ref());
        let (app, window, profile) = panel_app();
        see(&app, row("plain", &profile, json!({})));
        set_popover(&app, &window, None);
        let held = json!({ "url": "http://dl.example/plain", "dangerous": true });
        see(&app, row("plain", &profile, held.clone()));
        assert_eq!(
            popover(&app, &window),
            Some(Popover::Downloads),
            "a listed download that comes to need Keep opens the panel"
        );
        set_popover(&app, &window, None);
        let mut later = held;
        later["received"] = json!(1);
        see(&app, row("plain", &profile, later));
        assert_eq!(
            popover(&app, &window),
            None,
            "an update to the same held download doesn't reopen it"
        );
        let counts = ardia_telemetry::counts::take(on.as_ref());
        assert_eq!(
            counts
                .get("downloads_panel_held_opens")
                .and_then(|v| v.as_u64()),
            Some(1)
        );
    }

    #[test]
    fn the_panel_waits_behind_another_popover_and_other_profiles_downloads() {
        let (app, window, profile) = panel_app();
        set_popover(&app, &window, Some(Popover::Zoom));
        see(&app, row("one", &profile, json!({})));
        assert_eq!(popover(&app, &window), Some(Popover::Zoom));
        set_popover(&app, &window, None);
        see(&app, row("elsewhere", "Profile 9", json!({})));
        assert_eq!(
            popover(&app, &window),
            None,
            "a download this window doesn't list leaves it alone"
        );
        let state = app.store().snapshot();
        let fresh = row("fresh", &profile, json!({}));
        assert_eq!(
            downloads_panel_opens_for(&state, None, &fresh),
            None,
            "nothing opens for a download the list didn't take"
        );
    }

    #[test]
    fn a_scratch_instance_keeps_downloads_in_its_data_dir() {
        let data = Path::new("/tmp/scratch-data");
        let home = Path::new("/Users/someone");
        let target = Some(data.join("Downloads"));
        let pick = |scratch, current: &str| {
            scratch_download_folder(scratch, Some(data), Some(home), current)
        };
        assert_eq!(pick(true, "/Users/someone/Downloads"), target);
        assert_eq!(pick(true, "/Users/someone/Downloads/sub"), target);
        assert_eq!(pick(true, ""), target);
        assert_eq!(pick(true, "/tmp/scratch-data/Downloads"), None);
        assert_eq!(
            pick(true, "/tmp/chosen"),
            None,
            "a folder the test chose stays"
        );
        assert_eq!(
            pick(false, "/Users/someone/Downloads"),
            None,
            "an installed app is untouched"
        );
        assert_eq!(
            scratch_download_folder(true, None, Some(home), "/Users/someone/Downloads"),
            None
        );
    }

    #[test]
    fn a_delayed_download_snapshot_cannot_undo_new_progress_or_completion() {
        let mut before = DownloadList::default();
        before.upsert(row("one", "", json!({})));
        let mut after = before.clone();
        after.upsert(row("one", "", json!({"received":1})));
        after.end("two".into());
        assert!(changed_during_list(&before, &after, "one"));
        assert!(changed_during_list(&before, &after, "two"));
        assert!(!changed_during_list(&before, &after, "three"));
    }

    #[test]
    fn only_rows_that_ended_mark_how_far_the_engine_was_listed() {
        let loaded = json!({ "historyLoaded": true, "downloads": [
            { "id": "live", "state": "downloading", "startTime": 900.0 },
            { "id": "done", "state": "finished", "startTime": 500.0 },
            { "id": "gone", "state": "cancelled", "startTime": 700.0 },
            { "id": "private", "state": "failed", "startTime": 800.0, "offTheRecord": true },
        ] });
        let items = listed_items(&loaded);
        assert_eq!(listed_through(&loaded, &items), Some(700.0));
        assert_eq!(
            listed_through(&loaded, &items[..1]),
            Some(0.0),
            "a loaded history with nothing that ended marks the start of time"
        );
        assert_eq!(listed_through(&loaded, &[]), Some(0.0));
    }

    #[test]
    fn an_ended_row_keeps_the_destination_it_was_moved_to() {
        let row = |state: &str, path: &str| -> Download {
            serde_json::from_value(
                json!({ "id": "g", "url": "https://x.example/a", "filename": "a",
                "path": path, "state": state, "received": 1.0, "total": 1.0 }),
            )
            .unwrap()
        };
        let moved = row("finished", "/home/me/Moved/a");
        assert!(keeps_saved_destination(
            &moved,
            &row("finished", "/home/me/Downloads/a"),
            false
        ));
        assert!(!keeps_saved_destination(
            &moved,
            &row("finished", "/home/me/Moved/a"),
            false
        ));
        assert!(!keeps_saved_destination(
            &moved,
            &row("downloading", "/home/me/Downloads/a"),
            false
        ));
        assert!(!keeps_saved_destination(
            &row("downloading", "/home/me/Downloads/a.crdownload"),
            &row("finished", "/home/me/Downloads/a"),
            false
        ));
        assert!(!keeps_saved_destination(
            &row("finished", ""),
            &row("finished", "/home/me/Downloads/a"),
            false
        ));
        assert!(
            !keeps_saved_destination(&row("finished", "/home/me/Downloads/a"), &moved, true),
            "a move the mover knows is newer than the saved path"
        );
    }

    #[test]
    fn a_relist_revives_a_saved_transfer_that_was_still_running() {
        let saved = |state: &str| -> Download {
            serde_json::from_value(json!({ "id": "3f2504e0-4f89-41d3-9a0c-0305e82c3301",
                "url": "https://x.example/a", "filename": "a", "path": "/home/me/Downloads/a",
                "state": state, "received": 1.0, "total": 2.0 }))
            .unwrap()
        };
        let running = listed_items(&json!({ "downloads": [
            { "id": "3f2504e0-4f89-41d3-9a0c-0305e82c3301", "state": "downloading", "startTime": 5.0 },
        ] }))
        .remove(0);
        let restored = DownloadList::from_saved(vec![saved("downloading")]);
        assert!(relisted_still_applies(&restored, &running));
        let loaded = DownloadList::from_saved(vec![saved("downloading").saved()]);
        assert!(
            relisted_still_applies(&loaded, &running),
            "the loader writes a running row as failed, and the engine still says it runs"
        );
        let finished = saved("finished");
        let mut moved = finished.clone();
        moved.path = "/moved/kept.bin".into();
        assert!(relisted_unchanged(&finished, &finished));
        assert!(
            relisted_unchanged(&moved, &finished),
            "a file Ardia moved keeps its own path, so its row is unchanged"
        );
        assert!(!relisted_unchanged(&saved("failed"), &finished));
        let active = saved("downloading");
        assert!(!relisted_unchanged(&active, &active));
        let mut seen = restored;
        seen.upsert(saved("failed"));
        assert!(
            !relisted_still_applies(&seen, &running),
            "once the engine reports it, it is no longer a placeholder"
        );
    }

    #[test]
    fn a_listing_marks_nothing_until_the_engine_says_its_history_loaded() {
        let early = json!({ "downloads": [
            { "id": "this-session", "state": "finished", "startTime": 200.0 },
        ] });
        let items = listed_items(&early);
        assert_eq!(
            listed_through(&early, &items),
            None,
            "an engine that doesn't say"
        );
        let mut loading = early;
        loading["historyLoaded"] = json!(false);
        assert_eq!(
            listed_through(&loading, &items),
            None,
            "history still loading"
        );
        loading["historyLoaded"] = json!("true");
        assert_eq!(listed_through(&loading, &items), None, "not a bool");
        loading["historyLoaded"] = json!(true);
        assert_eq!(listed_through(&loading, &items), Some(200.0));
    }

    #[test]
    fn listed_rows_become_items_and_hostile_rows_are_skipped() {
        let items = listed_items(&json!({ "downloads": [
            { "id": "d1", "filename": "a.pdf", "state": "complete" },
            { "filename": "no id" },
            "not a row",
            null,
            { "id": 7 },
        ] }));
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].id, "d1");
        assert!(listed_items(&json!({ "downloads": "x" })).is_empty());
        assert!(listed_items(&json!(null)).is_empty());
        for value in crate::control_ops::tests::shared_hostile_values() {
            let _ = listed_items(&json!({ "downloads": [value] }));
        }
    }
}
