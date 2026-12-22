mod apply;
mod platform;
pub(crate) mod read;
mod search_engine;
mod services;
mod session_tabs;
mod spaces;
mod tab_batch;
mod unlock;

#[cfg(test)]
pub(crate) mod cases;
#[cfg(test)]
pub(crate) mod tests;

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use ardia_import_core::BookmarkNode;
use ardia_state::ProfileId;
use ardia_ui::host_data::{ImportPlan, StageState};
use serde_json::{Value, json};

use crate::coordinator::AppCoordinator;
use crate::import::{Family, definition};
use crate::import::{ImportRequest, ImportSource, read_source, stages_for};
use crate::import_readers::chromium_search_engine::{EngineMatch, ImportedSearchEngine};
use crate::import_readers::dia_tabs::DiaTabsResult;
use crate::import_readers::extensions::{self, ExtensionGroup, ImportedExtension};
use crate::import_readers::{
    Credential, HistoryEntry, ImportedFavicon, ImportedTab, ImportedTabGroup, PinNode,
    SpaceSuggestion,
};
use ardia_ui::host_data::ImportBrowserProfile;

pub use read::{read_plan, read_plan_reading, read_plan_with};
pub use spaces::{IncomingTab, profile_color_for};
pub use unlock::{ENCRYPTED_KINDS, UnlockedKey, UnlockedKeys, needs_unlock};

pub const SAFARI: &str = "safari";
pub const SAFARI_EXPORT: &str = "safari-export";

type Cookie = crate::import_readers::chromium_secrets::Cookie;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DiaOutcome {
    pub source: bool,
    pub file: bool,
    pub unreadable: bool,
    pub apple_script: bool,
    pub extra: bool,
}

#[derive(Default)]
pub struct ReadProfile {
    pub name: String,
    pub color: Option<String>,
    pub bookmarks: Option<Result<BookmarkNode, String>>,
    pub history: Option<Result<Vec<HistoryEntry>, String>>,
    pub passwords: Option<Result<Vec<Credential>, String>>,
    pub cookies: Option<Result<Vec<Cookie>, String>>,
    pub cards: Option<Result<Vec<crate::import_readers::ImportedCard>, String>>,
    pub tabs: Option<Result<Vec<ImportedTab>, String>>,
    pub tab_groups: Vec<ImportedTabGroup>,
    pub spaces: Option<Result<Vec<SpaceSuggestion>, String>>,
    pub favorites: Option<Result<Vec<ImportedTab>, String>>,
    pub extensions: Option<Vec<ImportedExtension>>,
    pub dia_spaces: Option<(Vec<SpaceSuggestion>, Option<String>)>,
    pub dia: DiaOutcome,
    pub separate_essentials: Option<bool>,
    pub every_container: Vec<i64>,
    pub arc_routing: Option<Result<crate::import_readers::arc_extras::Routing, String>>,
    pub arc_archive: Option<Result<crate::import_readers::arc_extras::Archive, String>>,
    pub arc_cached_icons: usize,
    pub favicons: Vec<ImportedFavicon>,
    pub notes: Vec<String>,
    pub refused: Vec<&'static str>,
    pub autofill: Option<Result<AutofillRead, String>>,
    pub search_engine: Option<ImportedSearchEngine>,
    pub default_profile: bool,
    pub secrets_left: usize,
}

pub type AutofillRead = (
    Vec<crate::import_readers::ImportedAddress>,
    Vec<crate::import_readers::ImportedCard>,
);

pub type DiaTabsReader<'a> = &'a dyn Fn() -> Option<Result<DiaTabsResult, String>>;

pub const APP_TAB_KINDS: [&str; 2] = ["tabs", "pinnedTabs"];
pub const DIA_SIDEBAR_KINDS: [&str; 3] = ["tabs", "pinnedTabs", "favorites"];
pub const SIDEBAR_UNREAD: &str = "Dia's sidebar file couldn't be read, so Ardia asked Dia for its open and pinned tabs: their folders, custom names and split views stay in Dia.";
pub const ARC_SIDEBAR_UNREAD: &str = "Arc's sidebar file couldn't be read, so its spaces, pinned tabs, open tabs and favorites weren't imported.";
pub const FAVORITES_LOCKED: &str = "Dia's Favorites weren't imported: they're in its sidebar file, which needs the keychain access you skipped.";

pub const DIA_NOT_BROUGHT: &str = "Dia's tabs couldn't be brought over:";

fn family(plan: &ImportPlan) -> Family {
    definition(&plan.source_id).map_or(Family::Chromium, |d| d.family)
}

pub(crate) fn wants(plan: &ImportPlan, kind: &str) -> bool {
    plan.kinds.iter().any(|k| k == kind)
}

pub const UNLOCK_IN_WINDOW: &str = "Open Import Browser Data to unlock it";

pub fn run(coordinator: &AppCoordinator, plan: ImportPlan) {
    run_locked(coordinator, plan, Vec::new());
}

pub fn run_without_unlocking(coordinator: &AppCoordinator, mut plan: ImportPlan) {
    if family(&plan) == Family::Firefox {
        run_locked(coordinator, plan, Vec::new());
        return;
    }
    plan.without_key = true;
    let locked: Vec<String> = plan
        .kinds
        .iter()
        .filter(|kind| ENCRYPTED_KINDS.contains(&kind.as_str()))
        .cloned()
        .collect();
    plan.kinds
        .retain(|kind| !ENCRYPTED_KINDS.contains(&kind.as_str()));
    run_locked(coordinator, plan, locked);
}

fn start_stages(stages: &mut [ardia_ui::host_data::ImportStage]) {
    for stage in stages {
        if stage.state == StageState::Waiting {
            stage.state = StageState::Running;
        }
    }
}

fn run_locked(coordinator: &AppCoordinator, plan: ImportPlan, locked: Vec<String>) {
    let cancel = Arc::new(AtomicBool::new(false));
    if let Some(previous) = coordinator
        .bridge
        .lock()
        .import_cancel
        .replace(Arc::clone(&cancel))
    {
        previous.store(true, Ordering::Release);
    }
    let kinds = if plan.file.is_some() && plan.source_id != SAFARI_EXPORT {
        vec!["bookmarks".to_owned()]
    } else {
        plan.kinds.clone()
    };
    let stages = stages_for(&ImportRequest {
        source: plan.source_id.clone(),
        data: kinds,
    });
    let mut stages = stages;
    for kind in &locked {
        if !stages.iter().any(|stage| &stage.key == kind) {
            let label = crate::import::DATA_LABELS
                .iter()
                .find(|(known, _)| known == kind)
                .map_or(kind.as_str(), |(_, label)| label);
            let mut stage = ardia_ui::host_data::ImportStage::new(kind, label);
            stage.state = StageState::Failed(UNLOCK_IN_WINDOW.to_owned());
            stages.push(stage);
        }
    }
    let nothing_to_read = plan.kinds.is_empty();
    let run = coordinator.begin_import(&plan.source_name, stages);
    coordinator.update_import(run, |progress| {
        progress.preparing = plan.profiles.len().max(1);
        start_stages(&mut progress.stages);
        if nothing_to_read {
            progress.finished = true;
        }
    });
    if nothing_to_read {
        coordinator.bridge.lock().import_cancel = None;
        return;
    }
    let home = crate::import::user_home();
    let unlocked = coordinator.take_unlocked_key(&plan.source_id);
    let consent = crate::counted::token();
    let me = coordinator.weak();
    let folders_from = coordinator
        .bridge
        .lock()
        .imported_folders
        .is_none()
        .then(|| coordinator.config.data_dir.clone());
    let spawned = std::thread::Builder::new()
        .name("ardia-import".into())
        .spawn(move || {
            let read = ardia_telemetry::counts::counting_under(consent.clone(), || {
                read_plan_with(&plan, home.as_deref(), &cancel, unlocked)
            });
            if cancel.load(Ordering::Acquire) {
                return;
            }
            let folders = folders_from.map(|dir| {
                dir.as_deref()
                    .map(|dir| {
                        crate::import::read_imported_folders(&ardia_state::DataDir::new(dir))
                    })
                    .unwrap_or_default()
            });
            if let Some(coordinator) = me.upgrade() {
                coordinator.post(move |coordinator| {
                    if let Some(folders) = folders {
                        coordinator
                            .bridge
                            .lock()
                            .imported_folders
                            .get_or_insert(folders);
                    }
                    coordinator.apply_import_after_asking(run, cancel, plan, read, consent)
                });
            }
        });
    if let Err(problem) = spawned {
        coordinator.import_failed(run, format!("the import couldn't start: {problem}"));
    }
}

pub(crate) fn plural(n: usize, word: &str) -> String {
    format!("{n} {word}{}", if n == 1 { "" } else { "s" })
}

type Pending = std::pin::Pin<Box<dyn std::future::Future<Output = (usize, Vec<String>)>>>;

const NOT_OPEN: &str = "the profile isn't open";

fn landed(count: usize) -> Pending {
    Box::pin(async move { (count, Vec::new()) })
}

fn main_window_for(
    state: &ardia_state::BrowserState,
    profile: &ProfileId,
) -> Option<ardia_state::WindowId> {
    let pick = |order: &[ardia_state::WindowId], same_profile: bool| {
        order
            .iter()
            .filter_map(|id| state.window(id.as_str()))
            .find(|w| {
                w.kind == ardia_state::windows::WindowKind::Main
                    && (!same_profile || &w.profile_id == profile)
            })
            .map(|w| w.id.clone())
    };
    pick(&state.focus_order, true)
        .or_else(|| pick(&state.focus_order, false))
        .or_else(|| pick(&state.window_order, true))
        .or_else(|| pick(&state.window_order, false))
}

impl AppCoordinator {
    fn store_page_window(&self, profile: &ProfileId) -> Option<ardia_state::WindowId> {
        self.import_window(profile)
    }

    pub(crate) fn open_in_extension_profile(&self, profile: &ProfileId, urls: &[String]) {
        let Some(window) = self.store_page_window(profile) else {
            return;
        };
        ardia_telemetry::counts::count("extension_profile_page_opens");
        if self.store.snapshot().focus_order.first() != Some(&window) {
            ardia_telemetry::counts::count("extension_profile_page_reroutes");
        }
        self.open_pages_in(&window, profile, urls);
    }

    pub(crate) fn open_store_pages(&self, profile: &ProfileId, urls: &[String]) {
        let Some(window) = self.store_page_window(profile) else {
            return;
        };
        ardia_telemetry::counts::add("import_extension_store_pages_opened", urls.len() as u64);
        self.open_pages_in(&window, profile, urls);
    }

    fn open_pages_in(&self, window: &ardia_state::WindowId, profile: &ProfileId, urls: &[String]) {
        let mut after = None;
        for url in urls {
            let action = ardia_state::Action::NewTab {
                window: window.clone(),
                tab: ardia_state::actions::NewTab {
                    url: Some(url.clone()),
                    profile: Some(profile.clone()),
                    background: true,
                    after: after.clone(),
                    ..ardia_state::actions::NewTab::default()
                },
            };
            self.show_held_windows_clicked_into(&action);
            let opened = self.dispatch_quietly(action).and_then(|o| o.tab);
            if opened.is_some() {
                after = opened;
            }
        }
    }

    pub(crate) fn mark_store_pages_opened(&self) {
        let run = self.bridge.lock().import.as_ref().map(|p| p.run);
        if let Some(run) = run {
            self.update_import(run, |progress| {
                if let Some(listing) = progress.extensions.as_mut() {
                    listing.store_opened = true;
                }
            });
        }
    }
}
