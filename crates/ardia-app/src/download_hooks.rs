use std::collections::{HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::Arc;

use ardia_engine::DownloadItem;
use ardia_state::actions::Action;
use ardia_state::downloads::{Download, DownloadState};
use parking_lot::Mutex;

use crate::control_decide::DownloadAsk;
use crate::coordinator::AppCoordinator;
use crate::download_mover::{DownloadMover, MoveResult, STORE_FILE};

const HANDLED_CAP: usize = 500;
const IN_PROGRESS_CAP: usize = 500;

pub type Claimant = Arc<dyn Fn(&Download) -> bool + Send + Sync>;

#[derive(Default)]
struct CappedSet {
    order: VecDeque<String>,
    members: HashSet<String>,
}

impl CappedSet {
    fn insert(&mut self, id: &str, cap: usize) {
        if self.members.insert(id.to_owned()) {
            self.order.push_back(id.to_owned());
        }
        if self.members.len() > cap
            && let Some(oldest) = self.order.pop_front()
        {
            self.members.remove(&oldest);
        }
    }

    fn remove(&mut self, id: &str) -> bool {
        if !self.members.remove(id) {
            return false;
        }
        self.order.retain(|x| x != id);
        true
    }

    fn contains(&self, id: &str) -> bool {
        self.members.contains(id)
    }
}

#[derive(Default)]
pub struct DownloadHooks {
    mover: Option<Arc<DownloadMover>>,
    handled: CappedSet,
    in_progress: CappedSet,
    last_approved: Option<Vec<String>>,
    claimant: Option<Claimant>,
}

static HOOKS: Mutex<Option<DownloadHooks>> = Mutex::new(None);

fn with_hooks<R>(run: impl FnOnce(&mut DownloadHooks) -> R) -> R {
    run(HOOKS.lock().get_or_insert_with(DownloadHooks::default))
}

pub fn claim_download(id: &str) {
    with_hooks(|hooks| hooks.handled.insert(id, HANDLED_CAP));
}

pub fn remember_download_move(id: &str, from: &str, to: &str) {
    if let Some(mover) = with_hooks(|hooks| hooks.mover.clone()) {
        mover.remember_move(id, from, to);
    }
}

fn file_name_of(path: &str) -> Option<&str> {
    path.rsplit('/').next().filter(|name| !name.is_empty())
}

impl AppCoordinator {
    fn download_mover(&self) -> Option<Arc<DownloadMover>> {
        if let Some(mover) = with_hooks(|hooks| hooks.mover.clone()) {
            return Some(mover);
        }
        let mover = self.open_download_mover()?;
        let folders = self.current_approved_download_folders();
        self.push_approved_download_folders(folders);
        Some(mover)
    }

    fn open_download_mover(&self) -> Option<Arc<DownloadMover>> {
        let home = std::env::var_os("HOME").map(PathBuf::from)?;
        let store = self.config.data_dir.as_ref().map(|d| d.join(STORE_FILE));
        let (made, journal) = DownloadMover::open(home, store);
        let made = Arc::new(made);
        let mover = with_hooks(|hooks| hooks.mover.get_or_insert(made.clone()).clone());
        if Arc::ptr_eq(&mover, &made) && !journal.is_empty() {
            self.recover_download_moves(made, journal);
        }
        Some(mover)
    }

    fn recover_download_moves(
        &self,
        mover: Arc<DownloadMover>,
        journal: serde_json::Map<String, serde_json::Value>,
    ) {
        let consent = crate::counted::token();
        let coordinator = self.weak();
        let spawned = std::thread::Builder::new()
            .name("ardia-download-recovery".into())
            .spawn(move || {
                let relocated = mover.recover(journal);
                if relocated.is_empty() {
                    return;
                }
                if let Some(coordinator) = coordinator.upgrade() {
                    coordinator.post(move |c| c.point_recovered_downloads(&relocated, consent));
                }
            });
        if spawned.is_err() {
            log::warn!("[automation] couldn't start recovering interrupted download moves");
        }
    }

    pub(crate) fn recover_download_moves_at_launch(&self) {
        if self.config.data_dir.is_none() || with_hooks(|hooks| hooks.mover.is_some()) {
            return;
        }
        let coordinator = self.weak();
        let carried = crate::counted::carried();
        let spawned = std::thread::Builder::new()
            .name("ardia-download-mover".into())
            .spawn(move || {
                let _counting = carried.enter();
                let Some(coordinator) = coordinator.upgrade() else {
                    return;
                };
                if with_hooks(|hooks| hooks.mover.is_some()) {
                    return;
                }
                if coordinator.open_download_mover().is_some() {
                    let folders = coordinator.current_approved_download_folders();
                    coordinator.push_approved_download_folders(folders);
                }
            });
        if spawned.is_err() {
            log::warn!("[automation] couldn't start opening the download mover");
        }
    }

    pub(crate) fn point_recovered_downloads(
        &self,
        relocated: &[(String, String)],
        consent: Option<ardia_telemetry::Consent>,
    ) {
        let pointed = relocated
            .iter()
            .filter(|(id, landed)| {
                self.point_download_row_at(&ardia_state::DownloadId::new(id.as_str()), landed)
            })
            .count();
        ardia_telemetry::counts::add_for(
            consent.as_ref(),
            "cli_download_rows_recovered",
            pointed as u64,
        );
    }

    pub(crate) fn point_download_row_at(&self, id: &ardia_state::DownloadId, landed: &str) -> bool {
        let state = self.store().snapshot();
        let Some(current) = state.downloads.items().iter().find(|d| &d.id == id) else {
            return false;
        };
        if current.path == landed {
            return false;
        }
        let mut moved = current.clone();
        moved.path = landed.to_owned();
        moved.filename =
            file_name_of(landed).map_or_else(|| current.filename.clone(), str::to_owned);
        moved.file = current
            .file
            .and_then(|_| ardia_state::downloads::FileIdentity::without_following(landed));
        self.dispatch_quietly(Action::UpsertDownload {
            download: Box::new(moved),
        });
        true
    }

    fn current_approved_download_folders(&self) -> Vec<String> {
        let (hooks, approvals) = self.active_decide_hooks();
        crate::control_decide::approved_download_folders(&hooks, &approvals)
    }

    pub(crate) fn push_approved_download_folders(&self, folders: Vec<String>) {
        let mover = with_hooks(|hooks| {
            let mover = hooks.mover.clone()?;
            if hooks.last_approved.as_ref() == Some(&folders) {
                return None;
            }
            hooks.last_approved = Some(folders.clone());
            Some(mover)
        });
        if let Some(mover) = mover {
            mover.set_approved_folders(&folders);
        }
    }

    pub(crate) fn note_download_item(&self, item: DownloadItem) -> DownloadItem {
        match self.download_mover() {
            Some(mover) => mover.note_download_event(item),
            None => item,
        }
    }

    pub(crate) fn note_download_for_hooks(&self, download: &Download) {
        let id = download.id.as_str();
        if self.note_download_for_arms(download) {
            with_hooks(|hooks| hooks.in_progress.remove(id));
            return;
        }
        let claimant = with_hooks(|hooks| hooks.claimant.clone());
        if claimant.is_some_and(|claims| claims(download)) {
            with_hooks(|hooks| hooks.in_progress.remove(id));
            return;
        }
        if download.state == DownloadState::Downloading {
            with_hooks(|hooks| hooks.in_progress.insert(id, IN_PROGRESS_CAP));
            return;
        }
        if !with_hooks(|hooks| hooks.in_progress.remove(id)) {
            return;
        }
        if download.state == DownloadState::Finished {
            self.settle_finished_download(download);
        }
    }

    fn settle_finished_download(&self, download: &Download) {
        let id = download.id.as_str();
        let skip = download.state != DownloadState::Finished
            || download.path.is_empty()
            || download.off_the_record == Some(true)
            || download.dangerous == Some(true);
        if skip || with_hooks(|hooks| hooks.handled.contains(id)) {
            return;
        }
        let Some(mover) = self.download_mover() else {
            return;
        };
        claim_download(id);
        let ask = DownloadAsk {
            url: download.url.clone(),
            filename: download.filename.clone(),
            mime: download.mime_type.clone(),
            size: if download.total > 0.0 {
                download.total
            } else {
                download.received
            },
            path: download.path.clone(),
            profile: download.profile.clone(),
        };
        let approved = self.current_approved_download_folders();
        self.push_approved_download_folders(approved.clone());
        let (id, filename, path) = (
            download.id.clone(),
            download.filename.clone(),
            download.path.clone(),
        );
        self.decide_download_then(ask, approved, move |me, folder| {
            let Some(folder) = folder else {
                return;
            };
            let coordinator = me.weak();
            let named = filename.clone();
            let carried = crate::counted::carried();
            let spawned = std::thread::Builder::new()
                .name("ardia-download-move".into())
                .spawn(move || {
                    let _counting = carried.enter();
                    let result = mover.move_download(&path, &folder);
                    if let Some(coordinator) = coordinator.upgrade() {
                        coordinator.post(move |c| c.finish_download_move(&id, &filename, result));
                    }
                });
            if let Err(problem) = spawned {
                log::warn!("[automation] download {named} wasn't moved ({problem})");
            }
        });
    }

    fn finish_download_move(
        &self,
        id: &ardia_state::DownloadId,
        filename: &str,
        result: MoveResult,
    ) {
        if let MoveResult::Failed {
            reason,
            staged_path,
            stray_path,
        } = &result
        {
            let at = staged_path
                .as_deref()
                .map(|p| format!("; it is at {p}"))
                .unwrap_or_default();
            log::warn!("[automation] download {filename} wasn't moved ({reason}){at}");
            if let Some(stray) = stray_path {
                log::warn!("[automation] a file that isn't this download was left at {stray}");
            }
        }
        let Some(landed) = result.landed() else {
            return;
        };
        self.point_download_row_at(id, landed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_recovered_move_points_its_download_row_at_the_file() {
        use ardia_engine::{BrowserEngine, MockBrowserEngine};
        let store = Arc::new(crate::test_fixtures::fresh_store(
            ardia_state::ids::IdGen::with_launch("s22"),
        ));
        let engine: Arc<dyn BrowserEngine> = Arc::new(MockBrowserEngine::started());
        let app = AppCoordinator::new(store, engine, crate::CoordinatorConfig::default());
        let row: Download = serde_json::from_value(serde_json::json!({
            "id": "dl-1",
            "path": "/Users/me/Downloads/report.pdf",
            "filename": "report.pdf",
            "state": "finished",
        }))
        .expect("row");
        app.dispatch_action(Action::UpsertDownload {
            download: Box::new(row),
        })
        .expect("listed");
        app.point_recovered_downloads(
            &[
                (
                    "dl-1".into(),
                    "/Users/me/Downloads/Bills/report (1).pdf".into(),
                ),
                ("gone".into(), "/x".into()),
            ],
            None,
        );
        let state = app.store().snapshot();
        let row = state
            .downloads
            .items()
            .iter()
            .find(|d| d.id.as_str() == "dl-1")
            .expect("row")
            .clone();
        assert_eq!(row.path, "/Users/me/Downloads/Bills/report (1).pdf");
        assert_eq!(row.filename, "report (1).pdf");
    }

    #[test]
    fn capped_sets_drop_the_oldest_and_forget_removed_ids() {
        let mut set = CappedSet::default();
        for n in 0..5 {
            set.insert(&format!("d{n}"), 3);
        }
        assert!(!set.contains("d0") && !set.contains("d1"));
        assert!(set.contains("d2") && set.contains("d4"));
        assert!(set.remove("d3"));
        assert!(!set.remove("d3"));
        set.insert("d2", 3);
        assert_eq!(set.order.len(), 2);
        assert_eq!(file_name_of("/a/b/c.pdf"), Some("c.pdf"));
        assert_eq!(file_name_of("/a/b/"), None);
    }
}
