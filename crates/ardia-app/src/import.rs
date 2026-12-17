use std::path::{Path, PathBuf};

use ardia_import_core::BookmarkNode;
use ardia_state::ProfileId;
use ardia_state::import::{BookmarkSource, import_bookmarks_file, import_chromium_profile};
pub use ardia_state::shortcuts::Platform;
use serde_json::{Value, json};

use ardia_ui::host_data::{
    HostTopics, ImportBrowser, ImportBrowserProfile, ImportPlan, ImportProgress, ImportStage,
    StageState,
};

use ardia_state::DataDir;
use ardia_state::bookmarks::BookmarkTree;
use ardia_state::persistence::documents;

use crate::bookmark_merge::{ImportedFolder, ImportedFolders, import_into_tree};
use crate::coordinator::AppCoordinator;

mod browsers;
mod discovery;
mod paths;

pub use browsers::{BROWSERS, windows_data_path, windows_roaming_path};
pub use discovery::*;
pub use paths::*;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ImportSource {
    ChromiumProfile { label: String, path: PathBuf },
    BookmarksFile { path: PathBuf },
}

impl ImportSource {
    pub fn label(&self) -> String {
        match self {
            Self::ChromiumProfile { label, .. } => label.clone(),
            Self::BookmarksFile { path } => path
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_else(|| "a bookmarks file".into()),
        }
    }
}

pub fn resolve_source(source: &str, home: Option<&Path>) -> Result<ImportSource, String> {
    if let Some(path) = source.strip_prefix("chromium:") {
        return Ok(ImportSource::ChromiumProfile {
            label: "Chromium".into(),
            path: PathBuf::from(path),
        });
    }
    if let Some(path) = source.strip_prefix("html:") {
        return Ok(ImportSource::BookmarksFile {
            path: PathBuf::from(path),
        });
    }
    let found = definition(source)
        .filter(|d| d.is_chromium_based())
        .ok_or_else(|| format!("Ardia can't import from {source:?} yet"))?;
    let home = home.ok_or("there's no home folder to look in")?;
    let root = found
        .data_dir(home)
        .ok_or_else(|| format!("Ardia can't import from {source:?} yet"))?;
    let path = if found.root_is_profile {
        root
    } else {
        root.join("Default")
    };
    Ok(ImportSource::ChromiumProfile {
        label: found.name.into(),
        path,
    })
}

pub fn read_source(source: &ImportSource) -> Result<BookmarkNode, String> {
    match source {
        ImportSource::ChromiumProfile { path, .. } => {
            import_chromium_profile(path).map_err(|e| e.to_string())
        }
        ImportSource::BookmarksFile { path } => {
            let kind = if path
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("json"))
            {
                BookmarkSource::Chromium
            } else {
                BookmarkSource::NetscapeHtml
            };
            import_bookmarks_file(kind, path).map_err(|e| e.to_string())
        }
    }
}

pub const DATA_LABELS: [(&str, &str); 13] = [
    ("bookmarks", "Bookmarks"),
    ("history", "History"),
    ("passwords", "Passwords"),
    ("cookies", "Cookies"),
    ("autofill", "Addresses and cards"),
    ("cards", "Payment Cards"),
    ("tabs", "Tabs"),
    ("spaces", "Spaces"),
    ("pinnedTabs", "Pinned Tabs"),
    ("favorites", "Favorites"),
    ("linkRules", "Air Traffic Control"),
    ("archive", "Archived tabs"),
    ("extensions", "Extensions"),
];

pub const SUPPORTED_KINDS: [&str; 13] = [
    "autofill",
    "tabs",
    "spaces",
    "pinnedTabs",
    "favorites",
    "linkRules",
    "archive",
    "bookmarks",
    "history",
    "passwords",
    "cookies",
    "cards",
    "extensions",
];
pub const SAFARI_KINDS: [&str; 3] = ["bookmarks", "history", "tabs"];

pub const NOT_YET: &str = "Not available yet";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImportRequest {
    pub source: String,
    pub data: Vec<String>,
}

pub fn parse_request(request: &str) -> ImportRequest {
    let whole = || ImportRequest {
        source: request.to_owned(),
        data: vec!["bookmarks".to_owned()],
    };
    if request.starts_with("chromium:") || request.starts_with("html:") {
        return whole();
    }
    match request.split_once(':') {
        Some((source, data)) => ImportRequest {
            source: source.to_owned(),
            data: data
                .split(',')
                .map(str::trim)
                .filter(|key| !key.is_empty())
                .map(str::to_owned)
                .collect(),
        },
        None => whole(),
    }
}

pub fn stages_for(request: &ImportRequest) -> Vec<ImportStage> {
    let mut stages: Vec<ImportStage> = Vec::new();
    for key in &request.data {
        if stages.iter().any(|stage| &stage.key == key) {
            continue;
        }
        let label = DATA_LABELS
            .iter()
            .find(|(known, _)| known == key)
            .map_or(key.as_str(), |(_, label)| label);
        let mut stage = ImportStage::new(key, label);
        if !SUPPORTED_KINDS.contains(&key.as_str()) {
            stage.state = StageState::Failed(NOT_YET.to_owned());
        }
        stages.push(stage);
    }
    stages
}

fn source_name(source: &str) -> String {
    definition(source)
        .map(|d| d.name.to_owned())
        .unwrap_or_else(|| {
            let mut chars = source.chars();
            chars
                .next()
                .map(|first| first.to_uppercase().chain(chars).collect())
                .unwrap_or_default()
        })
}

pub fn plan_for_request(
    source: &str,
    profile: ProfileId,
    home: Option<&Path>,
) -> Result<ImportPlan, String> {
    let request = parse_request(source);
    let name = source_name(&request.source);
    if request.source == crate::import_run::SAFARI {
        return Ok(ImportPlan {
            source_id: request.source.clone(),
            source_name: "Safari".into(),
            kinds: request.data,
            target: Some(profile),
            ..ImportPlan::default()
        });
    }
    if let Some(found) = definition(&request.source).filter(|d| d.family == Family::Firefox) {
        let root = home
            .and_then(|home| found.data_dir(home))
            .ok_or("there's no home folder to look in")?;
        let mut profiles = firefox_profiles(found, &root);
        profiles.sort_by_key(|p| !p.is_default);
        profiles.truncate(1);
        if profiles.is_empty() {
            return Err(format!("{} has no profiles on this computer", found.name));
        }
        return Ok(ImportPlan {
            source_id: found.id.to_owned(),
            source_name: found.name.to_owned(),
            profiles,
            kinds: request.data,
            target: Some(profile),
            ..ImportPlan::default()
        });
    }
    let plan = match resolve_source(&request.source, home)? {
        ImportSource::BookmarksFile { path } => ImportPlan {
            source_id: "html".into(),
            source_name: ImportSource::BookmarksFile { path: path.clone() }.label(),
            kinds: vec!["bookmarks".into()],
            target: Some(profile),
            file: Some(path.to_string_lossy().into_owned()),
            ..ImportPlan::default()
        },
        ImportSource::ChromiumProfile { label, path } => ImportPlan {
            source_id: request
                .source
                .split(':')
                .next()
                .unwrap_or_default()
                .to_owned(),
            source_name: if request.source.starts_with("chromium:") {
                label
            } else {
                name
            },
            profiles: vec![ImportBrowserProfile {
                id: path
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default(),
                path: path.to_string_lossy().into_owned(),
                is_default: true,
                ..ImportBrowserProfile::default()
            }],
            kinds: request.data,
            target: Some(profile),
            file: None,
            ..Default::default()
        },
    };
    Ok(plan)
}

pub fn start(coordinator: &AppCoordinator, source: String, profile: ProfileId) {
    let home = crate::import::user_home();
    match plan_for_request(&source, profile, home.as_deref()) {
        Ok(plan) => crate::import_run::run_without_unlocking(coordinator, plan),
        Err(problem) => {
            let request = parse_request(&source);
            let run = coordinator.begin_import(&source_name(&request.source), stages_for(&request));
            coordinator.import_failed(run, problem);
        }
    }
}

pub fn begin_browser_scan(bridge: &mut crate::coordinator::Bridge) -> u64 {
    bridge.import_browser_scans += 1;
    bridge.import_browser_scans
}

pub fn publish_browser_scan(
    bridge: &mut crate::coordinator::Bridge,
    scan: u64,
    found: Vec<ImportBrowser>,
) -> bool {
    if bridge.import_browser_scans != scan {
        return false;
    }
    bridge.import_browsers = Some(found);
    true
}

pub fn refresh_browsers(coordinator: &AppCoordinator) {
    let scan = begin_browser_scan(&mut coordinator.bridge.lock());
    let me = coordinator.weak();
    let home = crate::import::user_home();
    let carried = crate::counted::carried();
    let spawned = std::thread::Builder::new()
        .name("ardia-import-browsers".into())
        .spawn(move || {
            let _counting = carried.enter();
            let found = home
                .as_deref()
                .map(|home| detect_browsers(&Places::current(home)))
                .unwrap_or_default();
            if let Some(coordinator) = me.upgrade() {
                coordinator.post(move |coordinator| {
                    if publish_browser_scan(&mut coordinator.bridge.lock(), scan, found) {
                        coordinator.signal.emit(HostTopics::IMPORT);
                    }
                });
            }
        });
    if let Err(problem) = spawned {
        log::warn!("other browsers couldn't be listed: {problem}");
        coordinator.bridge.lock().import_browsers = Some(Vec::new());
        coordinator.signal.emit(HostTopics::IMPORT);
    }
}

pub fn run_plan(coordinator: &AppCoordinator, plan: ImportPlan) {
    crate::import_run::run(coordinator, plan);
}

impl AppCoordinator {
    pub fn import_progress(&self) -> Option<ImportProgress> {
        self.bridge.lock().import.clone()
    }

    pub fn begin_import(&self, source: &str, stages: Vec<ImportStage>) -> u64 {
        let run = {
            let mut bridge = self.bridge.lock();
            bridge.import_runs += 1;
            let run = bridge.import_runs;
            bridge.import = Some(ImportProgress::new(run, source, stages));
            run
        };
        self.signal.emit(HostTopics::IMPORT);
        run
    }

    pub(crate) fn update_import(&self, run: u64, change: impl FnOnce(&mut ImportProgress)) {
        let changed = {
            let mut bridge = self.bridge.lock();
            match bridge.import.as_mut() {
                Some(progress) if progress.run == run => {
                    change(progress);
                    true
                }
                _ => false,
            }
        };
        if changed {
            self.signal.emit(HostTopics::IMPORT);
        }
    }

    pub(crate) fn abort_import(&self) {
        let cancel = self.bridge.lock().import_cancel.take();
        if let Some(cancel) = cancel {
            cancel.store(true, std::sync::atomic::Ordering::Release);
            let run = self
                .bridge
                .lock()
                .import
                .as_ref()
                .map(|progress| progress.run);
            if let Some(run) = run {
                self.update_import(run, |progress| {
                    if !progress.finished {
                        progress.fail("Cancelled".to_owned());
                    }
                });
            }
        }
    }

    pub(crate) fn import_failed(&self, run: u64, problem: String) {
        self.update_import(run, |progress| progress.fail(problem.clone()));
    }

    fn imported_folders(&self) -> ImportedFolders {
        if let Some(known) = self.bridge.lock().imported_folders.clone() {
            return known;
        }
        let loaded = self
            .config
            .data_dir
            .as_deref()
            .map(|dir| read_imported_folders(&DataDir::new(dir)))
            .unwrap_or_default();
        self.bridge.lock().imported_folders = Some(loaded.clone());
        loaded
    }

    fn keep_imported_folders(&self, folders: ImportedFolders) {
        if let Some(dir) = self.config.data_dir.clone() {
            save_imported_folders(dir, imported_folders_value(&folders));
        }
        self.bridge.lock().imported_folders = Some(folders);
    }

    pub(crate) fn merge_import(
        &self,
        profile: &ProfileId,
        label: &str,
        imported: &BookmarkNode,
    ) -> Option<usize> {
        let state = self.store.snapshot();
        state.profile(profile.as_str())?;
        let key = state.engine_profile(profile);
        let now = ardia_state::store::now_ms();
        let mut made = self.imported_folders();
        let mut next = (*state).clone();
        let tree = std::sync::Arc::make_mut(
            std::sync::Arc::make_mut(&mut next.bookmarks)
                .entry(key.clone())
                .or_insert_with(|| std::sync::Arc::new(BookmarkTree::new(&key, now))),
        );
        let merged = import_into_tree(tree, self.store.ids(), &mut made, imported, label, now);
        if merged.links > 0 || merged.folders > 0 {
            self.store.replace(next);
        }
        self.keep_imported_folders(made);
        Some(merged.links)
    }
}

static FOLDER_SAVES: std::sync::Mutex<Option<std::collections::HashMap<PathBuf, u64>>> =
    std::sync::Mutex::new(None);

static FOLDER_WRITES: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn save_imported_folders(dir: PathBuf, value: Value) {
    let turn = {
        let mut saves = FOLDER_SAVES.lock().unwrap_or_else(|e| e.into_inner());
        let latest = saves
            .get_or_insert_with(Default::default)
            .entry(dir.clone())
            .or_default();
        *latest += 1;
        *latest
    };
    let write = move || {
        let _writing = FOLDER_WRITES.lock().unwrap_or_else(|e| e.into_inner());
        let stale = FOLDER_SAVES
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
            .and_then(|s| s.get(&dir))
            .is_some_and(|latest| *latest != turn);
        if stale {
            return;
        }
        if let Err(problem) = documents::write_versioned(
            &DataDir::new(&dir),
            IMPORTED_FOLDERS_DOCUMENT,
            "version",
            IMPORTED_FOLDERS_VERSION,
            value,
        ) {
            log::warn!("couldn't save which bookmark folders imports made: {problem}");
        }
    };
    if let Err(problem) = std::thread::Builder::new()
        .name("ardia-import-folders".into())
        .spawn(write)
    {
        log::warn!("couldn't save which bookmark folders imports made: {problem}");
    }
}

pub const IMPORTED_FOLDERS_DOCUMENT: &str = "imported-bookmarks.json";
pub const IMPORTED_FOLDERS_VERSION: u64 = 1;

pub fn read_imported_folders(dir: &DataDir) -> ImportedFolders {
    let documents::DocRead::Usable { doc, .. } = documents::read_versioned(
        dir,
        IMPORTED_FOLDERS_DOCUMENT,
        "version",
        IMPORTED_FOLDERS_VERSION,
    ) else {
        return ImportedFolders::new();
    };
    doc.get("folders")
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
        .filter_map(|(id, saved)| {
            let text = |key: &str| saved.get(key).and_then(Value::as_str).map(str::to_owned);
            Some((
                id.clone(),
                ImportedFolder {
                    source: text("source")?,
                    engine: text("engine")?,
                    wrapper: saved
                        .get("wrapper")
                        .and_then(Value::as_bool)
                        .unwrap_or(false),
                    adopted: saved
                        .get("adopted")
                        .and_then(Value::as_bool)
                        .unwrap_or(false),
                },
            ))
        })
        .collect()
}

pub fn imported_folders_value(folders: &ImportedFolders) -> Value {
    let entries: serde_json::Map<String, Value> = folders
        .iter()
        .map(|(id, folder)| {
            let mut saved = json!({ "source": folder.source, "engine": folder.engine });
            if folder.wrapper {
                saved["wrapper"] = json!(true);
            }
            if folder.adopted {
                saved["adopted"] = json!(true);
            }
            (id.clone(), saved)
        })
        .collect();
    json!({ "folders": entries })
}

#[cfg(test)]
mod tests;
