mod session_tabs;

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

pub const ENCRYPTED_KINDS: [&str; 2] = ["passwords", "cookies"];
pub const SAFARI: &str = "safari";
pub const SAFARI_EXPORT: &str = "safari-export";
const HISTORY_BATCH: usize = 2000;
const COOKIE_BATCH: usize = 500;

type Cookie = crate::import_readers::chromium_secrets::Cookie;
pub type UnlockedKey = Option<crate::import_readers::chromium_secrets::Key>;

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
pub const FAVORITES_LOCKED: &str = "Dia's Favorites weren't imported: they're in its sidebar file, which needs the keychain access you skipped.";

fn asks_app(plan: &ImportPlan) -> bool {
    plan.source_id == "dia" && crate::app_icons::browser_app_path("dia").is_some()
}

fn from_app(plan: &ImportPlan, asks: bool) -> Vec<&'static str> {
    if !asks {
        return Vec::new();
    }
    APP_TAB_KINDS
        .iter()
        .copied()
        .filter(|k| wants(plan, k))
        .collect()
}

fn dia_source(plan: &ImportPlan, asks: bool) -> bool {
    plan.source_id == "dia" && (asks || plan.profiles.iter().any(|p| p.dia_sidebar))
}

fn sidebar_kinds(plan: &ImportPlan, asks: bool) -> Vec<&'static str> {
    if !dia_source(plan, asks) {
        return Vec::new();
    }
    DIA_SIDEBAR_KINDS
        .iter()
        .copied()
        .filter(|k| wants(plan, k))
        .collect()
}

fn reads_sidebar_file(plan: &ImportPlan, profile: &ImportBrowserProfile, asks: bool) -> bool {
    profile.dia_sidebar && !plan.without_key && !sidebar_kinds(plan, asks).is_empty()
}

#[cfg(target_os = "macos")]
fn dia_tabs_from_dia() -> Option<Result<DiaTabsResult, String>> {
    use crate::import_readers::dia_tabs;
    crate::app_icons::browser_app_path("dia")?;
    Some(dia_tabs::read_from_dia().map_err(|problem| {
        let reason = match &problem {
            dia_tabs::DiaError::Locked(_) => "macOS didn't allow Ardia to ask Dia for them. Allow it in System Settings › Privacy & Security › Automation, then import again.".to_owned(),
            dia_tabs::DiaError::NotRunning(_) => "Dia didn't open.".to_owned(),
            _ => "Dia didn't answer.".to_owned(),
        };
        format!("{DIA_NOT_BROUGHT} {reason}")
    }))
}

#[cfg(not(target_os = "macos"))]
fn dia_tabs_from_dia() -> Option<Result<DiaTabsResult, String>> {
    None
}

pub const DIA_NOT_BROUGHT: &str = "Dia's tabs couldn't be brought over:";

fn family(plan: &ImportPlan) -> Family {
    definition(&plan.source_id).map_or(Family::Chromium, |d| d.family)
}

fn spaces_wanted(plan: &ImportPlan, all: Vec<SpaceSuggestion>) -> Vec<SpaceSuggestion> {
    all.into_iter()
        .filter(|space| {
            (!plan.spaces_chosen && plan.spaces.is_empty()) || plan.spaces.contains(&space.id)
        })
        .map(|mut space| {
            if !wants(plan, "pinnedTabs") {
                space.pinned.clear();
            }
            if !wants(plan, "tabs") {
                space.tabs.clear();
            }
            space
        })
        .collect()
}

#[cfg(target_os = "macos")]
fn dia_spaces_wanted(plan: &ImportPlan, all: Vec<SpaceSuggestion>) -> Vec<SpaceSuggestion> {
    all.into_iter()
        .map(|mut space| {
            if !wants(plan, "pinnedTabs") {
                space.pinned.clear();
            }
            if !wants(plan, "tabs") {
                space.tabs.clear();
                space.open_groups.clear();
            }
            if !wants(plan, "favorites") {
                space.favorites.clear();
            }
            space
        })
        .filter(|s| {
            !(s.pinned.is_empty()
                && s.tabs.is_empty()
                && s.open_groups.is_empty()
                && s.favorites.is_empty())
        })
        .collect()
}

fn by_spaces(plan: &ImportPlan) -> bool {
    definition(&plan.source_id)
        .is_some_and(|d| d.sidebar != ardia_ui::host_data::ImportSidebar::None)
        && ["tabs", "pinnedTabs", "spaces"]
            .iter()
            .any(|k| wants(plan, k))
}

fn wants(plan: &ImportPlan, kind: &str) -> bool {
    plan.kinds.iter().any(|k| k == kind)
}

fn if_present<T>(
    present: impl Fn() -> bool,
    read: impl FnOnce() -> Result<T, String>,
) -> Option<Result<T, String>> {
    if !present() {
        return None;
    }
    let found = read();
    if found.is_err() && !present() {
        return None;
    }
    Some(found)
}

pub fn needs_unlock(plan: &ImportPlan) -> bool {
    plan.kinds
        .iter()
        .any(|k| ENCRYPTED_KINDS.contains(&k.as_str()))
        || (!plan.without_key && wants(plan, "autofill"))
}

#[cfg(target_os = "macos")]
fn read_safari(plan: &ImportPlan, home: Option<&Path>) -> Result<ReadProfile, String> {
    use crate::import_readers::safari;
    let data = if plan.source_id == SAFARI_EXPORT {
        safari::load_export(Path::new(plan.file.as_deref().unwrap_or_default()))?
    } else {
        safari::load_direct_with(
            home.ok_or("there's no home folder to look in")?,
            wants(plan, "cookies"),
            ardia_state::store::now_ms() as f64,
        )?
    };
    let history = data.history();
    Ok(ReadProfile {
        name: String::new(),
        bookmarks: wants(plan, "bookmarks")
            .then(|| match (&data.bookmarks, &data.bookmarks_problem) {
                (Some(tree), _) => Some(Ok(tree.clone())),
                (None, Some(problem)) => Some(Err(problem.clone())),
                (None, None) => None,
            })
            .flatten(),
        history: wants(plan, "history").then_some(Ok(history)),
        passwords: (wants(plan, "passwords") && plan.source_id == SAFARI_EXPORT)
            .then_some(Ok(data.credentials)),
        cookies: (wants(plan, "cookies") && plan.source_id == SAFARI).then_some(Ok(data.cookies)),
        tabs: (wants(plan, "tabs") && plan.source_id == SAFARI).then(|| {
            Ok(data
                .tabs
                .iter()
                .map(|t| ImportedTab {
                    url: t.url.clone(),
                    title: t.title.clone(),
                    ..ImportedTab::default()
                })
                .collect())
        }),
        cards: (wants(plan, "cards") && plan.source_id == SAFARI_EXPORT).then_some(Ok(data.cards)),
        ..ReadProfile::default()
    })
}

#[cfg(not(target_os = "macos"))]
fn read_safari(_plan: &ImportPlan, _home: Option<&Path>) -> Result<ReadProfile, String> {
    Err("Safari can only be imported on a Mac".into())
}

fn decrypted<T>(
    outcome: crate::import_readers::chromium_secrets::Outcome<T>,
    word: &str,
    browser: &str,
    read: &mut ReadProfile,
) -> Result<Vec<T>, String> {
    if outcome.undecryptable == 0 {
        return Ok(outcome.items);
    }
    read.secrets_left += 1;
    ardia_telemetry::counts::add(
        if word == "password" {
            "import_passwords_undecryptable"
        } else {
            "import_cookies_undecryptable"
        },
        outcome.undecryptable as u64,
    );
    if outcome.items.is_empty() {
        return Err(format!("The {browser} key didn't decrypt any {word}s"));
    }
    read.notes.push(format!(
        "{} couldn't be decrypted.",
        plural(outcome.undecryptable, word)
    ));
    Ok(outcome.items)
}

fn read_secrets(
    plan: &ImportPlan,
    profile: &ImportBrowserProfile,
    key: &Result<crate::import_readers::chromium_secrets::Key, String>,
    cancel: &AtomicBool,
    read: &mut ReadProfile,
) {
    use crate::import_readers::chromium_secrets;
    let path = Path::new(&profile.path);
    let now = ardia_state::store::now_ms() as f64;
    let browser = plan.source_name.clone();
    let has = |kind: &str| crate::import::chromium_reads(path, kind);
    if wants(plan, "passwords") && !cancel.load(Ordering::Acquire) {
        let found = if_present(
            || has("passwords"),
            || match key {
                Ok(key) => chromium_secrets::logins(path, key, cancel)
                    .and_then(|outcome| decrypted(outcome, "password", &browser, read)),
                Err(problem) => Err(problem.clone()),
            },
        );
        read.passwords = found;
    }
    if wants(plan, "cookies") && !cancel.load(Ordering::Acquire) {
        let found = if_present(
            || has("cookies"),
            || match key {
                Ok(key) => chromium_secrets::cookies(path, key, now, cancel)
                    .and_then(|outcome| decrypted(outcome, "cookie", &browser, read)),
                Err(problem) => Err(problem.clone()),
            },
        );
        read.cookies = found;
    }
}

fn read_autofill(
    plan: &ImportPlan,
    profile: &Path,
    key: Option<&crate::import_readers::chromium_secrets::Key>,
    cancel: &AtomicBool,
    read: &mut ReadProfile,
) {
    use crate::import_readers::chromium_autofill;
    let Some(found) = if_present(
        || crate::import::chromium_reads(profile, "autofill"),
        || chromium_autofill::load(profile, key, cancel),
    ) else {
        return;
    };
    let found = match found {
        Ok(outcome) => {
            if outcome.locked_cards > 0 {
                read.notes.push(format!(
                    "Unlock {} to import {}.",
                    plan.source_name,
                    plural(outcome.locked_cards, "saved card")
                ));
            }
            if outcome.undecryptable > 0 {
                read.secrets_left += 1;
                read.notes.push(format!(
                    "{} couldn't be decrypted.",
                    plural(outcome.undecryptable, "card")
                ));
            }
            if outcome.addresses.len() >= chromium_autofill::MAX_ADDRESSES
                || outcome.cards.len() >= chromium_autofill::MAX_CARDS
            {
                ardia_telemetry::counts::count("import_autofill_capped");
            }
            ardia_telemetry::counts::add("import_cards_locked", outcome.locked_cards as u64);
            ardia_telemetry::counts::add(
                "import_cards_undecryptable",
                outcome.undecryptable as u64,
            );
            Ok((outcome.addresses, outcome.cards))
        }
        Err(problem) if problem == chromium_autofill::NO_AUTOFILL => Ok((Vec::new(), Vec::new())),
        Err(problem) => Err(problem),
    };
    read.autofill = Some(found);
}

fn zen_session_failure(dir: &Path, problem: String) -> Option<Result<Vec<ImportedTab>, String>> {
    let gone = problem == crate::import_readers::zen::NO_SESSION
        || (dir.is_dir() && crate::import_readers::zen::session_files(dir).is_empty());
    (!gone).then_some(Err(problem))
}

fn read_firefox(
    plan: &ImportPlan,
    profile: &ImportBrowserProfile,
    cancel: &AtomicBool,
) -> ReadProfile {
    use crate::import_readers::{favicons, firefox, firefox_logins, zen};
    let dir = PathBuf::from(&profile.path);
    let places = dir.join("places.sqlite");
    let has = |kind: &str| crate::import::firefox_reads(&dir, kind);
    let mut read = ReadProfile {
        name: profile.name.clone(),
        ..ReadProfile::default()
    };
    if wants(plan, "bookmarks") {
        read.bookmarks = if_present(|| has("bookmarks"), || firefox::bookmarks(&places));
    }
    if wants(plan, "history") {
        read.history = if_present(|| has("history"), || firefox::history(&places));
    }
    if cancel.load(Ordering::Acquire) {
        return read;
    }
    let zen_sidebar = definition(&plan.source_id)
        .is_some_and(|d| d.sidebar == ardia_ui::host_data::ImportSidebar::Zen);
    let sidebar = (by_spaces(plan) || (zen_sidebar && wants(plan, "favorites")))
        .then(|| zen::load(&dir, &profile.id));
    let mut session_icons = Vec::new();
    match sidebar {
        Some(Ok(sidebar)) if !sidebar.spaces.is_empty() => {
            if wants(plan, "favorites") {
                read.favorites = Some(Ok(sidebar.essentials.clone()));
            }
            read.separate_essentials = Some(sidebar.separate_essentials);
            read.every_container = sidebar
                .spaces
                .iter()
                .map(|s| s.container.unwrap_or(0))
                .collect();
            session_icons = sidebar.favicons.clone();
            read.spaces = Some(Ok(if by_spaces(plan) {
                spaces_wanted(plan, sidebar.spaces)
            } else {
                Vec::new()
            }));
        }
        Some(Err(problem)) if wants(plan, "tabs") && !has("tabs") => {
            read.tabs = zen_session_failure(&dir, problem);
        }
        _ if wants(plan, "tabs") => {
            read.tabs = if_present(
                || has("tabs"),
                || firefox::load_session(&dir).map(|session| session.tabs),
            );
        }
        _ => {}
    }
    if wants(plan, "passwords") {
        read.passwords = if_present(|| has("passwords"), || firefox_logins::logins(&dir, ""));
    }
    if wants(plan, "cookies") {
        let found = if_present(
            || has("cookies"),
            || firefox::cookies(&dir, ardia_state::store::now_ms() as f64),
        );
        if let Some(Ok(outcome)) = &found
            && outcome.skipped > 0
        {
            read.notes.push(format!(
                "{} from containers or private windows weren't imported.",
                plural(outcome.skipped, "cookie")
            ));
        }
        read.cookies = found.map(|found| found.map(|outcome| outcome.items));
    }
    let pages = read_pages(&read);
    let known = favicons::session_icons(&session_icons, &pages);
    read.favicons = favicons::firefox::merged(&dir, &pages, known);
    ardia_telemetry::counts::count("import_firefox_profiles");
    ardia_telemetry::counts::add("import_firefox_favicons", read.favicons.len() as u64);
    read
}

fn read_pages(read: &ReadProfile) -> Vec<String> {
    let ok = |v: &Option<Result<Vec<ImportedTab>, String>>| -> Vec<ImportedTab> {
        v.as_ref()
            .and_then(|r| r.as_ref().ok())
            .cloned()
            .unwrap_or_default()
    };
    let mut spaces: Vec<SpaceSuggestion> = read
        .spaces
        .as_ref()
        .and_then(|r| r.as_ref().ok())
        .cloned()
        .unwrap_or_default();
    if let Some((dia, _)) = &read.dia_spaces {
        spaces.extend(dia.iter().cloned());
    }
    crate::import_readers::favicon_pages(
        read.bookmarks.as_ref().and_then(|b| b.as_ref().ok()),
        &ok(&read.favorites),
        &spaces,
        &ok(&read.tabs),
    )
}

fn unlock_key(plan: &ImportPlan) -> Result<crate::import_readers::chromium_secrets::Key, String> {
    crate::import_readers::chromium_secrets::unlock(
        &plan.source_id,
        plan.profiles
            .first()
            .map(|profile| Path::new(&profile.path)),
    )
}

fn read_chromium(
    plan: &ImportPlan,
    profile: &ImportBrowserProfile,
    cancel: &AtomicBool,
    tabs_key: Option<&crate::import_readers::chromium_sessions::SessionKey>,
    asks: bool,
) -> ReadProfile {
    let path = PathBuf::from(&profile.path);
    let has = |kind: &str| crate::import::chromium_reads(&path, kind);
    let mut read = ReadProfile {
        name: profile.name.clone(),
        default_profile: profile.is_default,
        ..ReadProfile::default()
    };
    let reads_file = reads_sidebar_file(plan, profile, asks);
    let app_kinds = from_app(plan, asks);
    let locked_tabs = plan.without_key && profile.tabs_need_key;
    if wants(plan, "tabs")
        && family(plan) == Family::Chromium
        && !reads_file
        && !app_kinds.contains(&"tabs")
        && !locked_tabs
    {
        read.tabs = if_present(
            || has("tabs"),
            || {
                crate::import_readers::chromium_sessions::load(&path, tabs_key).map(|session| {
                    read.tab_groups = session.groups;
                    session.tabs
                })
            },
        );
    }
    if dia_source(plan, asks) {
        read.dia.source = true;
        if profile.dia_sidebar && !reads_file && wants(plan, "favorites") {
            read.refused.push("favorites");
            read.notes.push(FAVORITES_LOCKED.to_owned());
        }
    }
    #[cfg(target_os = "macos")]
    if reads_file {
        let sidebar = tabs_key
            .ok_or_else(|| "Unlock Dia to read its sidebar".to_owned())
            .and_then(|key| {
                crate::import_readers::dia_sidebar::load(&path, &profile.id, key.root_bytes())
            });
        match sidebar {
            Ok(found) if !found.spaces.is_empty() => {
                read.dia.file = true;
                read.dia_spaces = Some((
                    dia_spaces_wanted(plan, found.spaces),
                    found.primary_space_id,
                ));
            }
            _ => {
                read.dia.unreadable = true;
                if sidebar_kinds(plan, asks)
                    .into_iter()
                    .any(|k| app_kinds.contains(&k))
                {
                    read.notes.push(SIDEBAR_UNREAD.to_owned());
                }
                if wants(plan, "favorites") {
                    read.refused.push("favorites");
                }
            }
        }
    }
    read.dia.apple_script = !app_kinds.is_empty() && (!reads_file || read.dia.unreadable);
    if wants(plan, "bookmarks") {
        read.bookmarks = if_present(
            || has("bookmarks"),
            || {
                read_source(&ImportSource::ChromiumProfile {
                    label: plan.source_name.clone(),
                    path: path.clone(),
                })
            },
        );
    }
    if cancel.load(Ordering::Acquire) {
        return read;
    }
    if wants(plan, "history") {
        read.history = if_present(
            || has("history"),
            || crate::import_readers::chromium_history::read_cancellable(&path, cancel),
        );
    }
    if cancel.load(Ordering::Acquire) {
        return read;
    }
    if wants(plan, "extensions") {
        read.extensions = Some(extensions::list(&path));
    }
    read
}

pub fn read_plan(
    plan: &ImportPlan,
    home: Option<&Path>,
    cancel: &AtomicBool,
) -> Result<Vec<ReadProfile>, String> {
    read_plan_with(plan, home, cancel, None)
}

pub fn read_plan_with(
    plan: &ImportPlan,
    home: Option<&Path>,
    cancel: &AtomicBool,
    unlocked: UnlockedKey,
) -> Result<Vec<ReadProfile>, String> {
    let asks = asks_app(plan);
    read_plan_reading(plan, home, cancel, unlocked, asks, &dia_tabs_from_dia)
}

fn arc_reads(
    plan: &ImportPlan,
    home: Option<&Path>,
) -> Option<crate::import_readers::arc_sidebar::ArcSidebar> {
    if family(plan) != Family::Arc {
        return None;
    }
    crate::import_readers::arc_sidebar::load(&arc_folder_of_plan(plan, home)?)
}

fn arc_folder_of_plan(plan: &ImportPlan, home: Option<&Path>) -> Option<PathBuf> {
    let from_profile = plan.profiles.iter().find_map(|profile| {
        let user_data = crate::import::user_data_of_profile(Path::new(&profile.path), &profile.id)?;
        crate::import::arc_folder_of(user_data).map(Path::to_path_buf)
    });
    from_profile.or_else(|| crate::import::arc_folder(&crate::import::Places::current(home?)))
}

fn read_arc_extras(
    plan: &ImportPlan,
    home: Option<&Path>,
    sidebar: Option<&crate::import_readers::arc_sidebar::ArcSidebar>,
    read: &mut ReadProfile,
) {
    use crate::import_readers::{arc_extras, arc_sidebar};
    let Some(folder) = arc_folder_of_plan(plan, home) else {
        return;
    };
    let names: std::collections::HashMap<String, String> = sidebar
        .map(|s| {
            s.spaces
                .iter()
                .rev()
                .map(|sp| (sp.id.clone(), sp.name.clone()))
                .collect()
        })
        .unwrap_or_default();
    if wants(plan, "linkRules") {
        let file = folder.join(arc_extras::ROUTING_FILE);
        read.arc_routing = if_present(
            || !crate::import_readers::confirmed_absent(&file),
            || {
                arc_sidebar::bounded_read(&file, &folder, arc_extras::ROUTING_BYTES)
                    .ok_or_else(|| "No readable Arc Air Traffic Control rules".to_owned())
                    .and_then(|data| arc_extras::routing(&data, &names))
            },
        );
    }
    if wants(plan, "archive") {
        let file = folder.join(arc_extras::ARCHIVE_FILE);
        let data = arc_sidebar::bounded_read(&file, &folder, arc_extras::ARCHIVE_BYTES);
        read.arc_archive = Some(
            if data.is_none() && std::fs::symlink_metadata(&file).is_ok() {
                Err("Arc's archive couldn't be read".to_owned())
            } else {
                arc_extras::archive(
                    data.as_deref(),
                    home.and_then(|home| {
                        arc_extras::threshold(&arc_extras::preferences_file(home))
                    })
                    .as_deref(),
                    &names,
                )
            },
        );
    }
}

fn read_chromium_favicons(
    plan: &ImportPlan,
    home: Option<&Path>,
    profile: &ImportBrowserProfile,
    sidebar: Option<&crate::import_readers::arc_sidebar::ArcSidebar>,
    read: &mut ReadProfile,
) {
    use crate::import_readers::{arc_extras, favicons};
    let pages = read_pages(read);
    let mut found = favicons::chromium(&[Path::new(&profile.path)], &pages);
    if family(plan) == Family::Arc
        && let (Some(arc), Some(sidebar)) = (arc_folder_of_plan(plan, home), sidebar)
    {
        let cached = arc_extras::cached_favicons(
            &arc.join(arc_extras::ICON_CACHE_FOLDER),
            &arc,
            &sidebar.icon_items,
            &pages,
            &found,
        );
        read.arc_cached_icons = cached.len();
        found = favicons::preferring(cached, found);
    }
    read.favicons = found;
}

pub fn read_plan_reading(
    plan: &ImportPlan,
    home: Option<&Path>,
    cancel: &AtomicBool,
    unlocked: UnlockedKey,
    asks: bool,
    dia_tabs: DiaTabsReader<'_>,
) -> Result<Vec<ReadProfile>, String> {
    if plan.source_id == SAFARI || plan.source_id == SAFARI_EXPORT {
        return read_safari(plan, home).map(|read| vec![read]);
    }
    if let Some(file) = &plan.file {
        return Ok(vec![ReadProfile {
            bookmarks: Some(read_source(&ImportSource::BookmarksFile {
                path: PathBuf::from(file),
            })),
            ..ReadProfile::default()
        }]);
    }
    let chromium_based = family(plan) != Family::Firefox;
    let mut key = match unlocked {
        Some(key) => Some(Ok(key)),
        None if chromium_based && needs_unlock(plan) => Some(unlock_key(plan)),
        None => None,
    };
    let arc = arc_reads(plan, home);
    let app_kinds = from_app(plan, asks);
    let mut dia: Option<Option<Result<DiaTabsResult, String>>> = None;
    let disk = if app_kinds.is_empty() {
        Vec::new()
    } else {
        dia_disk_profiles(plan)
    };
    let mut out = Vec::new();
    for (index, profile) in plan.profiles.iter().enumerate() {
        if cancel.load(Ordering::Acquire) {
            break;
        }
        if !chromium_based {
            out.push(read_firefox(plan, profile, cancel));
            continue;
        }
        let tabs_key = key.as_ref().and_then(|k| k.as_ref().ok());
        let mut read = read_chromium(plan, profile, cancel, tabs_key, asks);
        if cancel.load(Ordering::Acquire) {
            break;
        }
        read.color = None;
        if let Some(key) = &key {
            read_secrets(plan, profile, key, cancel, &mut read);
        }
        if wants(plan, "autofill") && !cancel.load(Ordering::Acquire) {
            read_autofill(plan, Path::new(&profile.path), tabs_key, cancel, &mut read);
        }
        if index + 1 == plan.profiles.len() || cancel.load(Ordering::Acquire) {
            key = None;
        }
        if family(plan) == Family::Arc && by_spaces(plan) {
            let all = arc
                .as_ref()
                .map(|sidebar| {
                    sidebar
                        .spaces
                        .iter()
                        .filter(|s| s.profile_id == profile.id)
                        .cloned()
                        .collect()
                })
                .ok_or_else(|| "No Arc sidebar data".to_owned());
            read.spaces = Some(all.map(|all| spaces_wanted(plan, all)));
        }
        if family(plan) == Family::Arc && wants(plan, "favorites") {
            read.favorites = Some(Ok(arc
                .as_ref()
                .and_then(|sidebar| sidebar.favorites.get(&profile.id).cloned())
                .unwrap_or_default()));
        }
        if family(plan) == Family::Arc && index == 0 {
            read_arc_extras(plan, home, arc.as_ref(), &mut read);
        }
        if read.dia.apple_script {
            let asked = dia.get_or_insert_with(dia_tabs);
            match asked {
                Some(Ok(result)) => {
                    let brought = crate::import_readers::dia_tabs::profiles_for(result, &disk)
                        .get(&profile.id)
                        .map(|found| dia_profile_tabs(plan, found))
                        .unwrap_or_default();
                    if read.dia.unreadable && brought.is_empty() {
                        read.refused.extend(app_kinds.iter().copied());
                    }
                    read.tabs = Some(Ok(brought));
                }
                Some(Err(problem)) => read.tabs = Some(Err(problem.clone())),
                None => {}
            }
        }
        if cancel.load(Ordering::Acquire) {
            break;
        }
        read_chromium_favicons(plan, home, profile, arc.as_ref(), &mut read);
        read.search_engine =
            crate::import_readers::chromium_search_engine::read(Path::new(&profile.path));
        out.push(read);
    }
    if let Some(Some(Ok(result))) = &dia {
        if result.window_count == 0
            && let Some(first) = out.iter_mut().find(|r| r.dia.apple_script)
        {
            first.tabs = Some(Err(format!("{DIA_NOT_BROUGHT} Dia had no windows open.")));
        }
        let extra = crate::import_readers::dia_tabs::profiles_without_folder(
            result,
            &disk,
            wants(plan, "pinnedTabs"),
            wants(plan, "tabs"),
        );
        ardia_telemetry::counts::add(
            "import_dia_profiles_matched",
            crate::import_readers::dia_tabs::profiles_for(result, &disk).len() as u64,
        );
        ardia_telemetry::counts::add("import_dia_profiles_without_folder", extra.len() as u64);
        for extra in extra {
            out.push(ReadProfile {
                name: extra.name.clone(),
                tabs: Some(Ok(dia_profile_tabs(plan, extra))),
                dia: DiaOutcome {
                    source: true,
                    extra: true,
                    ..DiaOutcome::default()
                },
                ..ReadProfile::default()
            });
        }
    }
    Ok(out)
}

fn dia_disk_profiles(plan: &ImportPlan) -> Vec<(String, String)> {
    let listed = || {
        plan.profiles
            .iter()
            .map(|p| (p.id.clone(), p.name.clone()))
            .collect::<Vec<_>>()
    };
    let (Some(found), Some(root)) = (
        definition(&plan.source_id),
        plan.profiles
            .first()
            .and_then(|p| Path::new(&p.path).parent()),
    ) else {
        return listed();
    };
    let mut all: Vec<(String, String)> = crate::import::chromium_profiles(found, root)
        .into_iter()
        .map(|p| (p.id, p.name))
        .collect();
    for (id, name) in listed() {
        if !all.iter().any(|(known, _)| *known == id) {
            all.push((id, name));
        }
    }
    all
}

fn dia_profile_tabs(
    plan: &ImportPlan,
    found: &crate::import_readers::dia_tabs::DiaTabsProfile,
) -> Vec<ImportedTab> {
    let mut tabs = Vec::new();
    if wants(plan, "pinnedTabs") {
        tabs.extend(found.pinned.iter().cloned());
    }
    if wants(plan, "tabs") {
        tabs.extend(found.tabs.iter().cloned().map(|mut t| {
            t.pinned = false;
            t
        }));
    }
    tabs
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

#[derive(Clone, Debug, PartialEq)]
pub struct IncomingTab {
    pub url: String,
    pub title: String,
    pub custom_title: Option<String>,
    pub pin: Option<ardia_state::model::TabPin>,
    pub split_id: Option<String>,
}

impl IncomingTab {
    pub(crate) fn from_tab(tab: &ImportedTab, pin: Option<ardia_state::model::TabPin>) -> Self {
        IncomingTab {
            url: tab.url.clone(),
            title: tab.title.clone(),
            custom_title: tab.custom_title.clone(),
            pin,
            split_id: tab.split_id.clone(),
        }
    }

    pub(crate) fn from_pin(node: &PinNode, split_id: Option<String>) -> Self {
        IncomingTab {
            url: node.url.clone().unwrap_or_default(),
            title: node
                .page_title
                .clone()
                .unwrap_or_else(|| node.title.clone()),
            custom_title: node.page_title.is_some().then(|| node.title.clone()),
            pin: Some(ardia_state::model::TabPin::Row),
            split_id,
        }
    }
}

fn count_finished_import(
    tallies: &std::collections::HashMap<&'static str, Tally>,
    listing: Option<&ardia_ui::host_data::ExtensionListing>,
) {
    ardia_telemetry::counts::count("import_runs");
    let failed_kinds = tallies
        .values()
        .filter(|tally| matches!(tally.state(), StageState::Failed(_)))
        .count();
    ardia_telemetry::counts::add("import_kinds_done", (tallies.len() - failed_kinds) as u64);
    ardia_telemetry::counts::add("import_kinds_failed", failed_kinds as u64);
    if let Some(listing) = listing {
        use ardia_ui::host_data::LeftOutReason;
        let listed: usize = listing.targets.iter().map(|t| t.extensions.len()).sum();
        ardia_telemetry::counts::add("import_extensions_listed", listed as u64);
        for left in &listing.left_out {
            ardia_telemetry::counts::count(match left.reason {
                LeftOutReason::Installed => "import_extensions_skipped_installed",
                LeftOutReason::ManifestV2 => "import_extensions_skipped_mv2",
                LeftOutReason::Unpacked => "import_extensions_skipped_unpacked",
                LeftOutReason::Policy => "import_extensions_skipped_policy",
                LeftOutReason::External => "import_extensions_skipped_external",
                LeftOutReason::NotWebStore => "import_extensions_skipped_not_web_store",
            });
        }
    }
}

fn saved_origin(credential: &Credential) -> Option<String> {
    if credential.password.is_empty() {
        return None;
    }
    let source = match credential.realm.as_deref() {
        Some(realm) if realm.starts_with("http") => realm,
        _ => credential.url.as_str(),
    };
    let origin = crate::settings_services::origin_of_login(source);
    if origin.is_empty() {
        return None;
    }
    let lower = origin.to_ascii_lowercase();
    if !(lower.starts_with("http://") || lower.starts_with("https://")) {
        return Some(origin);
    }
    let parsed = url::Url::parse(&origin).ok()?;
    if !parsed.username().is_empty() || parsed.password().is_some() || parsed.host().is_none() {
        return None;
    }
    Some(parsed.origin().ascii_serialization())
}

pub(crate) fn plural(n: usize, word: &str) -> String {
    format!("{n} {word}{}", if n == 1 { "" } else { "s" })
}

pub fn profile_color_for(hex: &str) -> Option<ardia_theme::tokens::ProfileColor> {
    use ardia_theme::tokens::ProfileColor;
    let digits = hex.strip_prefix('#').unwrap_or(hex);
    let value = u32::from_str_radix(digits.get(..6)?, 16).ok()?;
    let channel = |shift: u32| ((value >> shift) & 255) as f64 / 255.0;
    let (r, g, b) = (channel(16), channel(8), channel(0));
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    if max - min < 0.08 {
        return Some(ProfileColor::Neutral);
    }
    let mut hue = if max == r {
        ((g - b) / (max - min) + 6.0) % 6.0
    } else if max == g {
        (b - r) / (max - min) + 2.0
    } else {
        (r - g) / (max - min) + 4.0
    };
    hue *= 60.0;
    let hues = [
        (ProfileColor::Red, 0.0),
        (ProfileColor::Orange, 25.0),
        (ProfileColor::Yellow, 45.0),
        (ProfileColor::Green, 140.0),
        (ProfileColor::Blue, 210.0),
        (ProfileColor::Purple, 265.0),
        (ProfileColor::Pink, 330.0),
        (ProfileColor::Red, 360.0),
    ];
    hues.iter()
        .fold(hues[0], |best, c| {
            if (c.1 - hue).abs() < (best.1 - hue).abs() {
                *c
            } else {
                best
            }
        })
        .0
        .into()
}

type Pending = std::pin::Pin<Box<dyn std::future::Future<Output = (usize, Vec<String>)>>>;

type Work = Box<dyn FnOnce(&AppCoordinator) -> Result<Pending, String>>;

struct Later {
    kind: Option<&'static str>,
    profile: ProfileId,
    bookmarks: bool,
    work: Work,
}

const NOT_OPEN: &str = "the profile isn't open";
const PROFILE_WAIT: std::time::Duration = std::time::Duration::from_secs(20);
const PROFILE_POLL: std::time::Duration = std::time::Duration::from_millis(40);
const AUTOFILL_BATCH: usize = 500;

fn landed(count: usize) -> Pending {
    Box::pin(async move { (count, Vec::new()) })
}

fn import_tick(wait: std::time::Duration) -> futures::channel::oneshot::Receiver<()> {
    crate::counted::sleep_under("import-wait", wait)
}

async fn import_profile_ready(
    me: &std::sync::Weak<AppCoordinator>,
    profile: &ProfileId,
    bookmarks: bool,
    cancel: &AtomicBool,
) -> bool {
    let deadline = std::time::Instant::now() + PROFILE_WAIT;
    loop {
        match me
            .upgrade()
            .map(|coordinator| coordinator.import_target_ready(profile, bookmarks))
        {
            None => return false,
            Some(Some(ready)) => return ready,
            Some(None) => {}
        }
        if cancel.load(Ordering::Acquire) || std::time::Instant::now() >= deadline {
            return false;
        }
        if import_tick(PROFILE_POLL).await.is_err() {
            return false;
        }
    }
}

fn pages_of(url: &str) -> String {
    url.split('#').next().unwrap_or(url).to_owned()
}

fn favicons_for(favicons: &[ImportedFavicon], urls: &[String]) -> Vec<ImportedFavicon> {
    let wanted: HashSet<String> = urls.iter().map(|u| pages_of(u)).collect();
    favicons
        .iter()
        .filter(|f| wanted.contains(&pages_of(&f.page)))
        .cloned()
        .collect()
}

fn favicons_later(
    later: &mut Vec<Later>,
    profile: &ProfileId,
    favicons: &[ImportedFavicon],
    urls: Vec<String>,
) {
    let icons = favicons_for(favicons, &urls);
    if icons.is_empty() || urls.is_empty() {
        return;
    }
    let profile = profile.clone();
    later.push(Later {
        kind: None,
        profile: profile.clone(),
        bookmarks: false,
        work: Box::new(move |coordinator| {
            coordinator.import_favicons(&profile, &icons, &urls);
            Ok(landed(0))
        }),
    });
}

struct EngineAdoption {
    source: String,
    engines: Vec<(bool, Option<ImportedSearchEngine>)>,
    first_setup: bool,
}

#[derive(Default)]
struct Tally {
    done: usize,
    problems: Vec<String>,
}

impl Tally {
    fn state(&self) -> StageState {
        if self.problems.is_empty() {
            StageState::Done
        } else {
            StageState::Failed(self.problems.join("; "))
        }
    }
}

#[derive(Default)]
pub struct UnlockedKeys {
    keys: std::collections::HashMap<String, crate::import_readers::chromium_secrets::Key>,
    generation: u64,
}

impl std::fmt::Debug for UnlockedKeys {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("UnlockedKeys")
    }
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

fn unlock_refused(name: &str) -> String {
    if cfg!(target_os = "macos") {
        format!(
            "macOS didn't allow access to {name}'s keychain item. Try again, or skip the encrypted data."
        )
    } else if cfg!(target_os = "linux") {
        format!(
            "The system keyring didn't allow access to {name}'s key. Unlock your keyring and try again, or skip the encrypted data."
        )
    } else {
        format!(
            "Windows didn't open {name}'s encryption key for this user. Try again, or skip the encrypted data."
        )
    }
}

impl AppCoordinator {
    pub(crate) fn take_unlocked_key(&self, browser: &str) -> UnlockedKey {
        self.bridge.lock().unlocked.keys.remove(browser)
    }

    pub(crate) fn forget_unlocked_keys(&self) {
        let mut bridge = self.bridge.lock();
        bridge.unlocked.generation += 1;
        bridge.unlocked.keys.clear();
    }

    pub(crate) fn unlock_browser(
        &self,
        browser: String,
        name: String,
    ) -> futures::channel::oneshot::Receiver<Result<(), String>> {
        let (answer, reply) = futures::channel::oneshot::channel();
        let started = self.bridge.lock().unlocked.generation;
        let me = self.weak();
        let spawned = std::thread::Builder::new()
            .name("ardia-import-unlock".into())
            .spawn(move || {
                let user_data = crate::import::browser_data_dir(&browser);
                let result =
                    crate::import_readers::chromium_secrets::unlock(&browser, user_data.as_deref());
                let outcome = match result {
                    Ok(key) => {
                        if let Some(me) = me.upgrade() {
                            let mut bridge = me.bridge.lock();
                            if bridge.unlocked.generation == started {
                                bridge.unlocked.keys.insert(browser.clone(), key);
                            }
                        }
                        Ok(())
                    }
                    Err(problem) => {
                        log::info!("{browser} didn't unlock: {problem}");
                        Err(unlock_refused(&name))
                    }
                };
                let _ = answer.send(outcome);
            });
        if let Err(problem) = spawned {
            log::warn!("unlocking didn't start: {problem}");
        }
        reply
    }

    fn import_destination(
        &self,
        index: usize,
        target: &ProfileId,
        name: &str,
        look: Option<(&Option<String>, &Option<String>)>,
        share_with: Option<&ProfileId>,
    ) -> Option<ProfileId> {
        if index == 0 {
            return Some(target.clone());
        }
        let name = if name.trim().is_empty() {
            "Space"
        } else {
            name
        };
        if let Some(existing) = crate::import_clash::replacing(&self.store.snapshot(), name) {
            return Some(existing);
        }
        let (color, icon) = look.map_or((None, None), |(color, emoji)| {
            (color.as_deref().and_then(profile_color_for), emoji.clone())
        });
        let made = self
            .dispatch_quietly(ardia_state::Action::CreateProfile {
                name: if name.trim().is_empty() {
                    "Space".to_owned()
                } else {
                    name.to_owned()
                },
                color,
                icon,
            })
            .and_then(|outcome| outcome.profile)?;
        if let Some(head) = share_with {
            let _ = self.dispatch_quietly(ardia_state::Action::ShareProfileData {
                profile: made.clone(),
                with: head.clone(),
            });
        }
        Some(made)
    }

    fn import_target_ready(&self, profile: &ProfileId, bookmarks: bool) -> Option<bool> {
        let state = self.store.snapshot();
        if self.engine().is_none() || state.profile(profile.as_str()).is_none() {
            return Some(false);
        }
        let _ = self.resolve_profile(profile);
        self.service_profile_dir(profile)?;
        if bookmarks && !self.engine_bookmarks_read(&state.engine_profile(profile)) {
            return None;
        }
        Some(true)
    }

    fn adopt_imported_engine(
        &self,
        adoption: EngineAdoption,
        consent: Option<&ardia_telemetry::Consent>,
    ) -> Option<ardia_ui::host_data::EngineNotice> {
        let EngineAdoption {
            source,
            engines,
            first_setup,
        } = adoption;
        if engines.is_empty() {
            return None;
        }
        let engine = engines
            .iter()
            .find(|(default, _)| *default)
            .or_else(|| engines.first())
            .and_then(|(_, engine)| engine.clone());
        let (outcome, notice, changed) = self.adopt_engine(engine, first_setup);
        let mut props = serde_json::Map::new();
        props.insert("source".into(), json!(source));
        props.insert("outcome".into(), json!(outcome));
        props.insert("changed".into(), json!(changed));
        props.insert(
            "offered".into(),
            json!(notice.as_ref().is_some_and(|n| n.offered)),
        );
        ardia_telemetry::capture_for("search_engine_import", props, consent);
        notice
    }

    fn search_engine_synced_in(&self) -> bool {
        let engine = self.bridge.lock().sync_engine.clone();
        engine.is_some_and(|engine| engine.published().search_engine_synced)
    }

    fn adopt_engine(
        &self,
        engine: Option<ImportedSearchEngine>,
        first_setup: bool,
    ) -> (
        &'static str,
        Option<ardia_ui::host_data::EngineNotice>,
        bool,
    ) {
        use ardia_state::omnibox::engines::{all_engines, built_in_engines, engine_by_id};
        use ardia_ui::host_data::{EngineChoice, EngineNotice};
        let Some(engine) = engine else {
            return ("source_default", None, false);
        };
        let state = self.store.snapshot();
        let settings = &state.settings;
        let listed = all_engines(
            &settings.custom_search_engines,
            &settings.extension_search_engines,
            &settings.custom_search_url,
        );
        let Some(found) =
            crate::import_readers::chromium_search_engine::match_engine(&engine, &listed)
        else {
            return ("unusable", None, false);
        };
        let outcome = match &found {
            EngineMatch::Known(id) if built_in_engines().iter().any(|e| &e.id == id) => "built_in",
            _ => "custom",
        };
        if settings
            .extension_search_engines
            .iter()
            .any(|e| e.is_default)
        {
            return (outcome, None, false);
        }
        let same = matches!(&found, EngineMatch::Known(id) if *id == settings.search_engine);
        let chosen = state.settings_meta.chosen_here("searchEngine")
            || settings.search_engine != ardia_state::settings::Settings::default().search_engine
            || self.search_engine_synced_in();
        if chosen && !first_setup {
            let (name, choice) = match &found {
                EngineMatch::Known(id) => {
                    let known = engine_by_id(&listed, id);
                    let choice = if settings.custom_search_engines.iter().any(|e| &e.id == id) {
                        EngineChoice::Custom {
                            name: known.name.clone(),
                            keyword: known.keyword.clone(),
                            url: known.url.clone(),
                        }
                    } else {
                        EngineChoice::Known(id.clone())
                    };
                    (known.name, choice)
                }
                EngineMatch::Custom { name, keyword, url } => (
                    name.clone(),
                    EngineChoice::Custom {
                        name: name.clone(),
                        keyword: keyword.clone(),
                        url: url.clone(),
                    },
                ),
            };
            let notice = (!same).then_some(EngineNotice {
                name,
                offered: true,
                choice,
            });
            return (outcome, notice, false);
        }
        let Some(id) = self.engine_id_for(&found) else {
            return ("unusable", None, false);
        };
        self.infer_search_engine(&id);
        let now = self.store.snapshot();
        let name = engine_by_id(
            &all_engines(
                &now.settings.custom_search_engines,
                &now.settings.extension_search_engines,
                &now.settings.custom_search_url,
            ),
            &id,
        )
        .name;
        let notice = (!same).then_some(EngineNotice {
            name,
            offered: false,
            choice: EngineChoice::Known(id),
        });
        (outcome, notice, !same)
    }

    fn engine_id_for(&self, found: &EngineMatch) -> Option<String> {
        let EngineMatch::Custom { name, keyword, url } = found else {
            let EngineMatch::Known(id) = found else {
                return None;
            };
            return Some(id.clone());
        };
        let settings = self.store.snapshot().settings.clone();
        let patch =
            ardia_ui::settings::subpages::engine_patch_for(&settings, None, name, keyword, url)
                .ok()?;
        self.dispatch_quietly(ardia_state::Action::UpdateSettings {
            patch,
            from_sync: false,
        })?;
        self.store
            .snapshot()
            .settings
            .custom_search_engines
            .iter()
            .find(|e| &e.url == url && &e.keyword == keyword)
            .map(|e| e.id.clone())
    }

    fn infer_search_engine(&self, id: &str) {
        let state = self.store.snapshot();
        let mut next = (*state).clone();
        let mut settings = (*next.settings).clone();
        let mut meta = (*next.settings_meta).clone();
        settings.apply(
            &mut meta,
            &ardia_state::settings::SettingsPatch::new().set("searchEngine", id),
            false,
            true,
        );
        next.settings = Arc::new(settings);
        next.settings_meta = Arc::new(meta);
        self.store.replace(next);
    }

    fn import_services(
        &self,
        profile: &ProfileId,
    ) -> Option<(Arc<dyn ardia_engine::BrowserEngine>, String)> {
        let engine = self.engine()?;
        let dir = self.service_profile_dir(profile)?;
        Some((engine, dir))
    }

    fn import_history(
        &self,
        profile: &ProfileId,
        entries: Vec<HistoryEntry>,
        cancel: &Arc<AtomicBool>,
    ) -> Result<Pending, String> {
        let rows: Vec<HistoryEntry> = entries
            .into_iter()
            .filter(|e| {
                crate::import_readers::is_web_url(&e.url)
                    && e.last_visit_ms.is_finite()
                    && e.last_visit_ms > 0.0
            })
            .collect();
        if rows.is_empty() {
            return Ok(Box::pin(async { (0, Vec::new()) }));
        }
        let (engine, dir) = self.import_services(profile).ok_or(NOT_OPEN)?;
        let consent = ardia_telemetry::counts::consent_in_scope();
        let known = self.store.snapshot().history_of(profile).cloned();
        let mut seen = HashSet::new();
        let fresh_counts: Vec<usize> = rows
            .chunks(HISTORY_BATCH)
            .map(|batch| {
                batch
                    .iter()
                    .filter(|e| {
                        known.as_ref().is_none_or(|h| h.get(&e.url).is_none())
                            && seen.insert(e.url.as_str())
                    })
                    .count()
            })
            .collect();
        let cancel = Arc::clone(cancel);
        Ok(Box::pin(async move {
            let (mut landed, mut problems) = (0, Vec::new());
            for (batch, fresh) in rows.chunks(HISTORY_BATCH).zip(fresh_counts) {
                if cancel.load(Ordering::Acquire) {
                    break;
                }
                ardia_telemetry::counts::add_for(consent.as_ref(), "import_history_batches", 1);
                let wire: Vec<Value> = batch.iter().map(HistoryEntry::wire).collect();
                let reply = ardia_engine::Services::new(engine.as_ref(), &dir)
                    .history()
                    .import(Value::Array(wire));
                match reply.await {
                    Ok(_) => landed += fresh,
                    Err(problem) => {
                        ardia_telemetry::counts::add_for(
                            consent.as_ref(),
                            "import_history_batches_failed",
                            1,
                        );
                        log::warn!("history didn't import: {problem}");
                        problems.push(problem.to_string());
                    }
                }
            }
            (landed, problems)
        }))
    }

    fn import_passwords(
        &self,
        profile: &ProfileId,
        credentials: Vec<Credential>,
        cancel: &Arc<AtomicBool>,
    ) -> Result<Pending, String> {
        if credentials.is_empty() {
            return Ok(Box::pin(async { (0, Vec::new()) }));
        }
        let (engine, dir) = self.import_services(profile).ok_or(NOT_OPEN)?;
        let consent = ardia_telemetry::counts::consent_in_scope();
        let cancel = Arc::clone(cancel);
        Ok(Box::pin(async move {
            let (mut saved, mut other) = (0u64, 0u64);
            let mut problems = Vec::new();
            for credential in credentials {
                if cancel.load(Ordering::Acquire) {
                    break;
                }
                let Some(origin) = saved_origin(&credential) else {
                    continue;
                };
                let reply = ardia_engine::Services::new(engine.as_ref(), &dir)
                    .passwords()
                    .add(&origin, &credential.username, credential.password);
                match reply.await {
                    Ok(_) => saved += 1,
                    Err(problem) => {
                        other += 1;
                        log::debug!("a password didn't import: {problem}");
                        if problems.is_empty() {
                            problems.push(problem.to_string());
                        }
                    }
                }
            }
            let mut props = serde_json::Map::new();
            props.insert("source".into(), serde_json::json!("browser"));
            props.insert("tried".into(), serde_json::json!(saved + other));
            props.insert("saved".into(), serde_json::json!(saved));
            props.insert("refused".into(), serde_json::json!(0));
            props.insert("not_landed".into(), serde_json::json!(0));
            props.insert("other".into(), serde_json::json!(other));
            ardia_telemetry::capture_for("password_import", props, consent.as_ref());
            (saved as usize, problems)
        }))
    }

    pub(crate) fn import_tab_list(
        &self,
        profile: &ProfileId,
        tabs: &[IncomingTab],
        group: Option<&str>,
        pinned_group: bool,
    ) -> Vec<ardia_state::TabId> {
        self.import_tab_list_after(profile, tabs, group, pinned_group, None)
    }

    pub(crate) fn import_tab_list_after(
        &self,
        profile: &ProfileId,
        tabs: &[IncomingTab],
        group: Option<&str>,
        pinned_group: bool,
        after: Option<&ardia_state::TabId>,
    ) -> Vec<ardia_state::TabId> {
        let state = self.store.snapshot();
        let page = |url: &str| url.split('#').next().unwrap_or(url).to_owned();
        let mut pinned: HashSet<String> = HashSet::new();
        let mut open: HashSet<String> = HashSet::new();
        let pinned_groups: HashSet<&ardia_state::TabId> = state
            .groups
            .values()
            .filter(|g| g.pinned)
            .flat_map(|g| g.tab_ids.iter())
            .collect();
        for tab in state.tabs.values().filter(|t| &t.profile_id == profile) {
            if tab.pin.is_some() || pinned_groups.contains(&tab.id) {
                pinned.insert(page(&tab.url));
            } else {
                open.insert(page(&tab.url));
            }
        }
        let mut usable: Vec<(&IncomingTab, bool)> = Vec::new();
        let mut at = 0;
        while at < tabs.len() {
            let split = tabs[at].split_id.as_ref();
            let mut end = at + 1;
            while split.is_some() && end < tabs.len() && tabs[end].split_id.as_ref() == split {
                end += 1;
            }
            let unit: Vec<&IncomingTab> = tabs[at..end]
                .iter()
                .filter(|t| crate::import_readers::is_web_url(&t.url))
                .collect();
            at = end;
            if unit.len() < 2 {
                for tab in unit {
                    let seen = if tab.pin.is_some() || pinned_group {
                        &mut pinned
                    } else {
                        &mut open
                    };
                    if seen.insert(page(&tab.url)) {
                        usable.push((tab, false));
                    }
                }
                continue;
            }
            let seen = if unit[0].pin.is_some() || pinned_group {
                &mut pinned
            } else {
                &mut open
            };
            if unit.iter().all(|t| seen.contains(&page(&t.url))) {
                continue;
            }
            for tab in &unit {
                seen.insert(page(&tab.url));
            }
            usable.extend(unit.into_iter().map(|tab| (tab, true)));
        }
        if usable.is_empty() {
            return Vec::new();
        }
        let Some(window) = self.import_window(profile) else {
            return Vec::new();
        };
        self.insert_import_tabs(profile, window, usable, group, pinned_group, after)
            .into_iter()
            .map(|(_, id)| id)
            .collect()
    }

    fn insert_import_tabs(
        &self,
        profile: &ProfileId,
        window: ardia_state::WindowId,
        usable: Vec<(&IncomingTab, bool)>,
        group: Option<&str>,
        pinned_group: bool,
        after: Option<&ardia_state::TabId>,
    ) -> Vec<(usize, ardia_state::TabId)> {
        let mut made = Vec::new();
        let mut loose = Vec::new();
        let mut panes: Vec<(String, Vec<ardia_state::TabId>)> = Vec::new();
        let mut after_tab = after.cloned();
        for (index, (tab, in_split)) in usable.into_iter().enumerate() {
            let Ok(snapshot) = serde_json::from_value::<ardia_state::tabs::TabSnapshot>(json!({
                "url": tab.url,
                "title": tab.title,
                "customTitle": tab.custom_title,
                "pinnedUrl": tab.pin.is_some().then_some(&tab.url),
                "profileId": profile.as_str(),
            })) else {
                continue;
            };
            let mut new_tab = ardia_state::actions::NewTab::restoring(snapshot);
            new_tab.background = true;
            new_tab.pin = tab.pin.clone();
            if tab.pin.is_none() {
                new_tab.after = after_tab.clone();
            } else if tab.pin == Some(ardia_state::model::TabPin::Row) {
                if let Some(prev) = after_tab.as_ref() {
                    new_tab.after = Some(prev.clone());
                } else {
                    let snap = self.store.snapshot();
                    let pinned_members = ardia_state::groups::pinned_group_members(&snap.groups);
                    new_tab.index = snap.windows.get(&window).map(|w| {
                        w.tab_ids
                            .iter()
                            .rposition(|id| {
                                snap.tabs
                                    .get(id)
                                    .is_some_and(|t| t.is_pinned() || pinned_members.contains(id))
                            })
                            .map_or(0, |i| i + 1)
                    });
                }
            }
            let Some(id) = self
                .dispatch_quietly(ardia_state::Action::NewTab {
                    window: window.clone(),
                    tab: new_tab,
                })
                .and_then(|outcome| outcome.tab)
            else {
                continue;
            };
            if tab.pin.is_none() || tab.pin == Some(ardia_state::model::TabPin::Row) {
                after_tab = Some(id.clone());
            }
            if tab.pin.is_none() {
                loose.push(id.clone());
            }
            if let Some(split) = tab.split_id.as_ref().filter(|_| in_split) {
                match panes.iter_mut().find(|(key, _)| key == split) {
                    Some((_, ids)) => ids.push(id.clone()),
                    None => panes.push((split.clone(), vec![id.clone()])),
                }
            }
            made.push((index, id));
        }
        if !made.is_empty() {
            let _ = self.dispatch_quietly(ardia_state::Action::SleepTabs {
                tabs: made.iter().map(|(_, id)| id.clone()).collect(),
            });
        }
        if let Some(name) = group
            && !loose.is_empty()
        {
            let _ = self.dispatch_quietly(ardia_state::Action::GroupTabs {
                tabs: loose,
                name: name.to_owned(),
                pinned: pinned_group,
            });
        }
        for (_, ids) in panes {
            for chunk in ids.chunks(ardia_state::splits::MAX_SPLIT_PANES) {
                if chunk.len() >= 2 {
                    let _ = self.dispatch_quietly(ardia_state::Action::SplitTabs {
                        tabs: chunk.to_vec(),
                        orientation: ardia_state::model::Orientation::Horizontal,
                    });
                }
            }
        }
        made
    }

    pub(crate) fn import_space(
        &self,
        profile: &ProfileId,
        space: &SpaceSuggestion,
    ) -> (usize, usize) {
        let splits_before = self.store.snapshot().splits.len();
        let (mut count, mut skipped, mut groups) = (0, 0, 0);
        if !space.favorites.is_empty() {
            count += self.import_favorites(profile, &space.favorites);
        }
        let mut made_rows = 0usize;
        let mut last_pinned: Option<ardia_state::TabId> = None;
        let mut row_run: Vec<IncomingTab> = Vec::new();
        let flush_rows = |row_run: &mut Vec<IncomingTab>,
                          last_pinned: &mut Option<ardia_state::TabId>,
                          made_rows: &mut usize,
                          count: &mut usize| {
            if row_run.is_empty() {
                return;
            }
            let added =
                self.import_tab_list_after(profile, row_run, None, false, last_pinned.as_ref());
            if let Some(tail) = added.last() {
                *last_pinned = Some(tail.clone());
            }
            *made_rows += added.len();
            *count += added.len();
            row_run.clear();
        };
        for (index, node) in space.pinned.iter().enumerate() {
            match (&node.url, node.role.as_deref()) {
                (Some(_), _) => row_run.push(IncomingTab::from_pin(node, None)),
                (None, Some(crate::import_readers::SPLIT_ROLE)) => row_run.extend(
                    node.children
                        .iter()
                        .filter(|c| c.url.is_some())
                        .map(|c| IncomingTab::from_pin(c, Some(format!("pinned-{index}")))),
                ),
                (None, role)
                    if node.is_folder() && !role.is_some_and(|r| r.starts_with("live")) =>
                {
                    flush_rows(&mut row_run, &mut last_pinned, &mut made_rows, &mut count);
                    let (tabs, made, tail) =
                        self.import_folder_tree_after(profile, node, true, &mut skipped, None);
                    count += tabs;
                    groups += made;
                    if tail.is_some() {
                        last_pinned = tail;
                    }
                }
                _ => {}
            }
        }
        flush_rows(&mut row_run, &mut last_pinned, &mut made_rows, &mut count);
        let open: Vec<IncomingTab> = space
            .tabs
            .iter()
            .map(|t| {
                let mut tab = t.clone();
                tab.pinned = false;
                IncomingTab::from_tab(&tab, None)
            })
            .collect();
        let mut last_open: Option<ardia_state::TabId> = None;
        for node in &space.open_groups {
            if node.is_folder() && node.role.as_deref() != Some(crate::import_readers::SPLIT_ROLE) {
                let (tabs, made, tail) = self.import_folder_tree_after(
                    profile,
                    node,
                    false,
                    &mut skipped,
                    last_open.as_ref(),
                );
                count += tabs;
                groups += made;
                if tail.is_some() {
                    last_open = tail;
                }
            }
        }
        count += self
            .import_tab_list_after(profile, &open, Some("Imported"), false, last_open.as_ref())
            .len();
        ardia_telemetry::counts::add("imported_pinned_rows", made_rows as u64);
        ardia_telemetry::counts::add(
            "imported_splits",
            self.store
                .snapshot()
                .splits
                .len()
                .saturating_sub(splits_before) as u64,
        );
        self.bridge.lock().import_groups_made += groups;
        (count, skipped)
    }

    fn import_favorites(&self, profile: &ProfileId, tabs: &[ImportedTab]) -> usize {
        let tiles: Vec<IncomingTab> = tabs
            .iter()
            .map(|t| {
                let mut tile = IncomingTab::from_tab(t, Some(ardia_state::model::TabPin::TILE));
                tile.split_id = None;
                tile
            })
            .collect();
        self.import_tab_list(profile, &tiles, None, false).len()
    }

    fn import_autofill(
        &self,
        profile: &ProfileId,
        addresses: Vec<crate::import_readers::ImportedAddress>,
        cards: Vec<crate::import_readers::ImportedCard>,
        cancel: &Arc<AtomicBool>,
        addresses_landed: std::rc::Rc<std::cell::Cell<usize>>,
    ) -> Result<Pending, String> {
        let addresses: Vec<_> = addresses.into_iter().filter(|a| !a.is_empty()).collect();
        let cards: Vec<_> = cards
            .into_iter()
            .filter(|card| crate::import_readers::card_digit_count(&card.number).is_some())
            .collect();
        if addresses.is_empty() && cards.is_empty() {
            return Ok(landed(0));
        }
        let (engine, dir) = self.import_services(profile).ok_or(NOT_OPEN)?;
        let cancel = Arc::clone(cancel);
        Ok(Box::pin(async move {
            let (mut made, mut problems) = (0usize, Vec::new());
            let mut start = 0;
            while start < addresses.len().max(cards.len()) {
                if cancel.load(Ordering::Acquire) {
                    break;
                }
                let slice = |len: usize| start.min(len)..(start + AUTOFILL_BATCH).min(len);
                let wire = crate::import_readers::autofill_wire(
                    &addresses[slice(addresses.len())],
                    &cards[slice(cards.len())],
                );
                start += AUTOFILL_BATCH;
                let Ok(data) = serde_json::from_str::<Value>(&wire) else {
                    problems.push("the cards couldn't be prepared".to_owned());
                    break;
                };
                match ardia_engine::Services::new(engine.as_ref(), &dir)
                    .autofill()
                    .import(data)
                    .await
                {
                    Ok(reply) => {
                        let field = |key: &str| {
                            reply.get(key).and_then(Value::as_u64).unwrap_or(0) as usize
                        };
                        addresses_landed.set(addresses_landed.get() + field("addresses"));
                        made += field("addresses") + field("cards");
                    }
                    Err(problem) => {
                        log::warn!("cards didn't import: {problem}");
                        problems.push(problem.to_string());
                        break;
                    }
                }
            }
            (made, problems)
        }))
    }

    fn import_cookies(
        &self,
        profile: &ProfileId,
        cookies: Vec<Cookie>,
        cancel: &Arc<AtomicBool>,
    ) -> Result<Pending, String> {
        if cookies.is_empty() {
            return Ok(Box::pin(async { (0, Vec::new()) }));
        }
        let (engine, dir) = self.import_services(profile).ok_or(NOT_OPEN)?;
        let consent = ardia_telemetry::counts::consent_in_scope();
        let cancel = Arc::clone(cancel);
        Ok(Box::pin(async move {
            let (mut landed, mut problems) = (0, Vec::new());
            for batch in cookies.chunks(COOKIE_BATCH) {
                if cancel.load(Ordering::Acquire) {
                    break;
                }
                let wire: Vec<Value> = batch.iter().map(Cookie::wire).collect();
                let reply = ardia_engine::Services::new(engine.as_ref(), &dir).call_secret(
                    "ac_cookies_import",
                    json!({ "cookies": wire, "replaceOlder": false }),
                );
                match reply.await {
                    Ok(reply) => {
                        let count = |key: &str| reply.get(key).and_then(Value::as_u64).unwrap_or(0);
                        landed += count("imported") as usize;
                        ardia_telemetry::counts::add_for(
                            consent.as_ref(),
                            "import_cookies_rejected",
                            count("rejected"),
                        );
                    }
                    Err(problem) => {
                        log::warn!("cookies didn't import: {problem}");
                        problems.push(problem.to_string());
                        break;
                    }
                }
            }
            (landed, problems)
        }))
    }

    fn installed_extension_ids(&self, profile: &ProfileId) -> HashSet<String> {
        self.bridge
            .lock()
            .extension_lists
            .get(profile)
            .map(|items| items.iter().map(|(item, _)| item.id.clone()).collect())
            .unwrap_or_default()
    }

    pub(crate) fn apply_import(
        &self,
        run: u64,
        cancel: &Arc<AtomicBool>,
        plan: ImportPlan,
        read: Result<Vec<ReadProfile>, String>,
        consent: Option<ardia_telemetry::Consent>,
    ) {
        ardia_telemetry::counts::counting_under(consent.clone(), || {
            self.apply_import_under(run, cancel, plan, read, consent)
        });
    }

    fn apply_import_under(
        &self,
        run: u64,
        cancel: &Arc<AtomicBool>,
        plan: ImportPlan,
        read: Result<Vec<ReadProfile>, String>,
        consent: Option<ardia_telemetry::Consent>,
    ) {
        let read = match read {
            Ok(read) => read,
            Err(problem) => {
                self.import_failed(run, problem);
                return;
            }
        };
        let target = plan
            .target
            .clone()
            .unwrap_or_else(|| self.store.snapshot().last_active_profile());
        let mut tallies: std::collections::HashMap<&'static str, Tally> =
            std::collections::HashMap::new();
        let mut groups = Vec::new();
        let mut later: Vec<Later> = Vec::new();
        let addresses_landed = std::rc::Rc::new(std::cell::Cell::new(0usize));
        let mut engines: Vec<(bool, Option<ImportedSearchEngine>)> = Vec::new();
        let mut destinations = 0usize;
        let mut notes: Vec<String> = Vec::new();
        let mut arc_homes: std::collections::HashMap<String, ProfileId> =
            std::collections::HashMap::new();
        let mut arc_home: Option<ProfileId> = None;
        let mut arc_routing = None;
        let mut arc_archive = None;
        let mut arc_glyphs = 0usize;
        let mut arc_cached = 0usize;
        let zen = definition(&plan.source_id)
            .is_some_and(|d| d.sidebar == ardia_ui::host_data::ImportSidebar::Zen);
        let arc = family(&plan) == Family::Arc;
        for mut profile in read {
            if cancel.load(Ordering::Acquire) {
                return;
            }
            notes.append(&mut profile.notes);
            for kind in profile.refused.drain(..) {
                tallies
                    .entry(kind)
                    .or_default()
                    .problems
                    .push(format!("{}: refused", profile.name));
            }
            if arc_routing.is_none() {
                arc_routing = profile.arc_routing.take();
            }
            if arc_archive.is_none() {
                arc_archive = profile.arc_archive.take();
            }
            arc_cached += profile.arc_cached_icons;
            ardia_telemetry::counts::add("import_secrets_left", profile.secrets_left as u64);
            if plan.file.is_none()
                && definition(&plan.source_id).is_some_and(|d| d.is_chromium_based())
                && !profile.dia.extra
            {
                engines.push((profile.default_profile, profile.search_engine.take()));
            }
            let favicons = std::mem::take(&mut profile.favicons);
            let mut destination = None;
            let mut space_favorites: Option<Vec<Vec<ImportedTab>>> = None;
            let mut members: Vec<Vec<ProfileId>> = Vec::new();
            let mut data_partition = 0usize;
            if let Some(spaces) = profile.spaces.take() {
                let tally = tallies.entry("tabs").or_default();
                match spaces {
                    Ok(spaces) => {
                        let favorites = match profile.favorites.take() {
                            Some(Ok(tabs)) => tabs,
                            Some(Err(problem)) => {
                                tallies
                                    .entry("favorites")
                                    .or_default()
                                    .problems
                                    .push(problem);
                                Vec::new()
                            }
                            None => Vec::new(),
                        };
                        let planned = crate::import_apply::plan_sidebar(
                            zen,
                            spaces,
                            favorites,
                            profile.separate_essentials,
                            &profile.every_container,
                        );
                        let tally = tallies.entry("tabs").or_default();
                        data_partition = planned.data_partition;
                        let partitions = planned
                            .spaces
                            .iter()
                            .map(|p| p.partition)
                            .max()
                            .map_or(0, |m| m + 1);
                        members = vec![Vec::new(); partitions.max(planned.data_partition + 1)];
                        let mut starters = 0;
                        for entry in &planned.spaces {
                            let (space, glyphed) = if arc {
                                crate::import_apply::with_arc_glyph(entry.space.clone())
                            } else {
                                (entry.space.clone(), false)
                            };
                            arc_glyphs += usize::from(glyphed);
                            let name = if space.name.is_empty() {
                                "Space".to_owned()
                            } else {
                                space.name.clone()
                            };
                            let head = members[entry.partition].first().cloned();
                            let shared = planned.shares_top_apps
                                && planned
                                    .spaces
                                    .iter()
                                    .filter(|p| p.partition == entry.partition)
                                    .count()
                                    > 1;
                            let first = destinations == 0;
                            let Some(dest) = self.import_destination(
                                destinations,
                                &target,
                                &name,
                                Some((&space.color, &space.emoji)),
                                head.as_ref(),
                            ) else {
                                tally
                                    .problems
                                    .push(format!("{name}: the profile isn't open"));
                                continue;
                            };
                            destinations += 1;
                            if shared {
                                let _ = self.dispatch_quietly(ardia_state::Action::UpdateProfile {
                                    profile: dest.clone(),
                                    patch: ardia_state::ProfilePatch {
                                        share_top_apps: Some(true),
                                        ..ardia_state::ProfilePatch::default()
                                    },
                                });
                            }
                            if first && self.adopt_space_identity(&dest, &space) {
                                starters += 1;
                            }
                            members[entry.partition].push(dest.clone());
                            arc_homes.insert(space.id.clone(), dest.clone());
                            favicons_later(
                                &mut later,
                                &dest,
                                &favicons,
                                crate::import_readers::favicon_pages(
                                    None,
                                    &[],
                                    std::slice::from_ref(&space),
                                    &[],
                                ),
                            );
                            let (tabs, skipped) = self.import_space(&dest, &space);
                            tally.done += tabs;
                            if skipped > 0 {
                                notes.push(format!(
                                    "{} in {name}'s folders weren't imported: each folder brings up to 5,000 links.",
                                    plural(skipped, "link")
                                ));
                            }
                            if arc {
                                self.apply_arc_theme(&dest, space.theme.as_deref());
                            }
                        }
                        destination = members
                            .get(planned.data_partition)
                            .and_then(|m| m.first().cloned());
                        let containers = planned
                            .spaces
                            .iter()
                            .filter(|p| p.partition != planned.data_partition)
                            .count();
                        space_favorites = Some(planned.favorites);
                        ardia_telemetry::counts::add(
                            "imported_spaces",
                            planned.spaces.len() as u64,
                        );
                        ardia_telemetry::counts::add(
                            "imported_container_spaces",
                            containers as u64,
                        );
                        ardia_telemetry::counts::add(
                            "imported_data_profiles",
                            members.iter().filter(|m| !m.is_empty()).count() as u64,
                        );
                        ardia_telemetry::counts::add("imported_starters_named", starters);
                    }
                    Err(problem) => tally.problems.push(problem),
                }
            }
            let destination = match destination {
                Some(found) => Some(found),
                None => {
                    let made =
                        self.import_destination(destinations, &target, &profile.name, None, None);
                    destinations += usize::from(made.is_some());
                    made
                }
            };
            let Some(destination) = destination else {
                for key in ["bookmarks", "history", "passwords", "cookies", "tabs"] {
                    tallies
                        .entry(key)
                        .or_default()
                        .problems
                        .push(format!("{}: the profile isn't open", profile.name));
                }
                continue;
            };
            if members.len() <= data_partition {
                members.resize(data_partition + 1, Vec::new());
            }
            if members[data_partition].is_empty() {
                members[data_partition].push(destination.clone());
            }
            if arc_home.is_none() && arc {
                arc_home = Some(destination.clone());
            }
            if let Some(lists) = space_favorites.take() {
                let mut essentials = 0;
                for (partition, tabs) in lists.into_iter().enumerate() {
                    if let Some(head) = members.get(partition).and_then(|m| m.first()) {
                        favicons_later(
                            &mut later,
                            head,
                            &favicons,
                            tabs.iter().map(|t| t.url.clone()).collect(),
                        );
                        essentials += self.import_favorites(head, &tabs);
                    }
                }
                tallies.entry("favorites").or_default().done += essentials;
                tallies.entry("tabs").or_default().done += essentials;
                ardia_telemetry::counts::add("imported_essentials", essentials as u64);
            }
            if let Some((dia_spaces, primary)) = profile.dia_spaces.take() {
                let primary = primary.or_else(|| dia_spaces.first().map(|s| s.id.clone()));
                let (mut tabs, mut groups_made, mut own) = (0, 0, 0);
                for space in &dia_spaces {
                    let into = if Some(&space.id) == primary.as_ref() {
                        Some(destination.clone())
                    } else {
                        let made = self.import_destination(
                            destinations.max(1),
                            &target,
                            &space.name,
                            Some((&space.color, &None)),
                            Some(&destination),
                        );
                        destinations += usize::from(made.is_some());
                        made
                    };
                    let Some(into) = into else {
                        continue;
                    };
                    own += usize::from(into != destination);
                    favicons_later(
                        &mut later,
                        &into,
                        &favicons,
                        crate::import_readers::favicon_pages(
                            None,
                            &[],
                            std::slice::from_ref(space),
                            &[],
                        ),
                    );
                    let before = self.bridge.lock().import_groups_made;
                    let (made, skipped) = self.import_space(&into, space);
                    tabs += made;
                    groups_made += self.bridge.lock().import_groups_made - before;
                    if skipped > 0 {
                        notes.push(format!(
                            "{} in Dia's folders weren't imported: each folder brings up to 5,000 links.",
                            plural(skipped, "link")
                        ));
                    }
                }
                tallies.entry("tabs").or_default().done += tabs;
                if wants(&plan, "pinnedTabs") {
                    tallies.entry("pinnedTabs").or_default();
                }
                if wants(&plan, "favorites") {
                    tallies.entry("favorites").or_default();
                }
                ardia_telemetry::counts::add("import_dia_groups", groups_made as u64);
                ardia_telemetry::counts::add("import_dia_space_profiles", own as u64);
            }
            if profile.dia.source && !profile.dia.extra {
                ardia_telemetry::counts::add(
                    "import_dia_sidebar_files",
                    u64::from(profile.dia.file),
                );
                ardia_telemetry::counts::add(
                    "import_dia_sidebar_unreadable",
                    u64::from(profile.dia.unreadable),
                );
                ardia_telemetry::counts::add(
                    "import_dia_applescript_profiles",
                    u64::from(profile.dia.apple_script),
                );
            }
            let mut data_urls: Vec<String> = Vec::new();
            if let Some(Ok(tabs)) = &profile.tabs {
                data_urls.extend(tabs.iter().map(|t| t.url.clone()));
            }
            if let Some(Ok(tabs)) = &profile.favorites {
                data_urls.extend(tabs.iter().map(|t| t.url.clone()));
            }
            if let Some(Ok(tree)) = &profile.bookmarks {
                data_urls.extend(crate::import_readers::favicon_pages(
                    Some(tree),
                    &[],
                    &[],
                    &[],
                ));
            }
            favicons_later(&mut later, &destination, &favicons, data_urls);
            let mut defer = |kind: &'static str, bookmarks: bool, work: Work| {
                later.push(Later {
                    kind: Some(kind),
                    profile: destination.clone(),
                    bookmarks,
                    work,
                });
            };
            if let Some(tree) = profile.bookmarks {
                tallies.entry("bookmarks").or_default();
                match tree {
                    Ok(tree) => {
                        let (into, label) = (destination.clone(), plan.source_name.clone());
                        defer(
                            "bookmarks",
                            true,
                            Box::new(move |coordinator| {
                                coordinator
                                    .merge_import(&into, &label, &tree)
                                    .map(landed)
                                    .ok_or_else(|| NOT_OPEN.to_owned())
                            }),
                        );
                    }
                    Err(problem) => tallies
                        .entry("bookmarks")
                        .or_default()
                        .problems
                        .push(problem),
                }
            }
            if let Some(history) = profile.history {
                tallies.entry("history").or_default();
                match history {
                    Ok(entries) => {
                        let (into, stop) = (destination.clone(), Arc::clone(cancel));
                        defer(
                            "history",
                            false,
                            Box::new(move |coordinator| {
                                coordinator.import_history(&into, entries, &stop)
                            }),
                        );
                    }
                    Err(problem) => tallies.entry("history").or_default().problems.push(problem),
                }
            }
            if let Some(passwords) = profile.passwords {
                tallies.entry("passwords").or_default();
                match passwords {
                    Ok(found) => {
                        let (into, stop) = (destination.clone(), Arc::clone(cancel));
                        defer(
                            "passwords",
                            false,
                            Box::new(move |coordinator| {
                                coordinator.import_passwords(&into, found, &stop)
                            }),
                        );
                    }
                    Err(problem) => tallies
                        .entry("passwords")
                        .or_default()
                        .problems
                        .push(problem),
                }
            }
            if let Some(cookies) = profile.cookies {
                tallies.entry("cookies").or_default();
                match cookies {
                    Ok(found) => {
                        let (into, stop) = (destination.clone(), Arc::clone(cancel));
                        defer(
                            "cookies",
                            false,
                            Box::new(move |coordinator| {
                                coordinator.import_cookies(&into, found, &stop)
                            }),
                        );
                    }
                    Err(problem) => tallies.entry("cookies").or_default().problems.push(problem),
                }
            }
            for (kind, found) in [
                (
                    "cards",
                    profile.cards.map(|r| r.map(|cards| (Vec::new(), cards))),
                ),
                ("autofill", profile.autofill),
            ] {
                let Some(found) = found else {
                    continue;
                };
                tallies.entry(kind).or_default();
                match found {
                    Ok((addresses, cards)) => {
                        let (into, stop, counted) = (
                            destination.clone(),
                            Arc::clone(cancel),
                            std::rc::Rc::clone(&addresses_landed),
                        );
                        defer(
                            kind,
                            false,
                            Box::new(move |coordinator| {
                                coordinator.import_autofill(&into, addresses, cards, &stop, counted)
                            }),
                        );
                    }
                    Err(problem) => tallies.entry(kind).or_default().problems.push(problem),
                }
            }
            if let Some(tabs) = profile.tabs {
                let tally = tallies.entry("tabs").or_default();
                match tabs {
                    Ok(tabs) if family(&plan) == Family::Chromium && !profile.dia.source => {
                        tally.done +=
                            self.import_chromium_windows(&destination, &tabs, &profile.tab_groups);
                    }
                    Ok(tabs) => tally.done += self.import_tabs(&destination, &tabs),
                    Err(problem) => tally.problems.push(problem),
                }
            }
            if let Some(favorites) = profile.favorites {
                let tally = tallies.entry("favorites").or_default();
                match favorites {
                    Ok(tabs) => tally.done += self.import_favorites(&destination, &tabs),
                    Err(problem) => tally.problems.push(problem),
                }
            }
            if let Some(list) = profile.extensions {
                let profile_name = self
                    .store
                    .snapshot()
                    .profile(destination.as_str())
                    .map(|p| p.name.clone())
                    .unwrap_or_default();
                tallies.entry("extensions").or_default().done += list.len();
                groups.push(ExtensionGroup {
                    profile_id: destination,
                    profile_name,
                    list,
                });
            }
        }
        let homes_named = |name: &str| {
            let state = self.store.snapshot();
            state
                .profile_order
                .iter()
                .find(|id| {
                    state
                        .profile(id.as_str())
                        .is_some_and(|p| p.name.trim().eq_ignore_ascii_case(name.trim()))
                })
                .cloned()
        };
        let homes = crate::import_apply::ArcHomes {
            spaces: &arc_homes,
            named: &homes_named,
            fallback: arc_home.unwrap_or_else(|| target.clone()),
        };
        let mut routed = None;
        let mut archived = None;
        if let Some(routing) = arc_routing {
            let tally = tallies.entry("linkRules").or_default();
            match routing {
                Ok(routing) => {
                    let r = self.import_arc_routing(&routing, &homes);
                    tally.done += r.rules;
                    routed = Some(r);
                }
                Err(problem) => tally.problems.push(problem),
            }
        }
        if let Some(archive) = arc_archive {
            let tally = tallies.entry("archive").or_default();
            match archive {
                Ok(archive) => {
                    let a = self.import_arc_archive(&archive, &homes);
                    tally.done += a.tabs;
                    archived = Some(a);
                }
                Err(problem) => tally.problems.push(problem),
            }
        }
        if arc {
            notes.extend(crate::import_apply::arc_notes(
                routed.as_ref(),
                archived.as_ref(),
            ));
            ardia_telemetry::counts::add(
                "import_arc_rules",
                routed.as_ref().map_or(0, |r| r.rules) as u64,
            );
            ardia_telemetry::counts::add(
                "import_arc_rules_skipped",
                routed.as_ref().map_or(0, |r| r.skipped) as u64,
            );
            ardia_telemetry::counts::add(
                "import_arc_archived_tabs",
                archived.as_ref().map_or(0, |a| a.tabs) as u64,
            );
            ardia_telemetry::counts::add("import_arc_glyph_icons", arc_glyphs as u64);
            ardia_telemetry::counts::add("import_arc_cached_icons", arc_cached as u64);
        }
        let mut seen_notes = HashSet::new();
        notes.retain(|n| seen_notes.insert(n.clone()));
        let run_notes = notes;
        let adoption = EngineAdoption {
            source: plan.source_id.clone(),
            engines,
            first_setup: plan.first_setup,
        };
        self.update_import(run, |progress| {
            progress.notes = run_notes.clone();
        });
        for kind in ["spaces", "pinnedTabs"] {
            if !wants(&plan, kind) {
                continue;
            }
            if let Some(tabs) = tallies.get("tabs").map(|t| (t.done, t.problems.clone())) {
                let tally = tallies.entry(kind).or_default();
                tally.done = tabs.0;
                tally.problems = tabs.1;
            }
        }
        if cancel.load(Ordering::Acquire) {
            return;
        }
        let listing = extensions::plan_listing(&plan.source_name, &groups, |profile| {
            self.installed_extension_ids(profile)
        });
        if later.is_empty() {
            self.finish_import(run, cancel, tallies, listing, adoption, consent);
            return;
        }
        let me = self.weak();
        let cancel = Arc::clone(cancel);
        self.spawn(async move {
            for job in later {
                if cancel.load(Ordering::Acquire) {
                    return;
                }
                let ready = import_profile_ready(&me, &job.profile, job.bookmarks, &cancel).await;
                if cancel.load(Ordering::Acquire) {
                    return;
                }
                let Some(coordinator) = me.upgrade() else {
                    return;
                };
                let writes = if ready {
                    ardia_telemetry::counts::counting_under(consent.clone(), || {
                        (job.work)(&coordinator)
                    })
                } else {
                    Err(NOT_OPEN.to_owned())
                };
                drop(coordinator);
                let (landed, problems) = match writes {
                    Ok(writes) => writes.await,
                    Err(problem) => (0, vec![problem]),
                };
                if let Some(kind) = job.kind {
                    let tally = tallies.entry(kind).or_default();
                    tally.done += landed;
                    tally.problems.extend(problems);
                }
            }
            if cancel.load(Ordering::Acquire) {
                return;
            }
            if let Some(coordinator) = me.upgrade() {
                let addresses = addresses_landed.get();
                coordinator.update_import(run, |progress| progress.addresses = addresses);
                coordinator.finish_import(run, &cancel, tallies, listing, adoption, consent);
            }
        });
    }

    fn finish_import(
        &self,
        run: u64,
        cancel: &Arc<AtomicBool>,
        tallies: std::collections::HashMap<&'static str, Tally>,
        listing: Option<ardia_ui::host_data::ExtensionListing>,
        adoption: EngineAdoption,
        consent: Option<ardia_telemetry::Consent>,
    ) {
        if cancel.load(Ordering::Acquire) {
            return;
        }
        let notice = self.adopt_imported_engine(adoption, consent.as_ref());
        ardia_telemetry::counts::counting_under(consent, || {
            count_finished_import(&tallies, listing.as_ref())
        });
        self.update_import(run, |progress| {
            progress.search_engine = notice.clone();
            for stage in &mut progress.stages {
                if let Some(tally) = tallies.get(stage.key.as_str()) {
                    stage.done = tally.done;
                    stage.total = Some(tally.done);
                    stage.state = tally.state();
                } else if stage.state == StageState::Running {
                    stage.state = StageState::Done;
                }
            }
            progress.extensions = listing;
            progress.finished = true;
        });
        let mut bridge = self.bridge.lock();
        if bridge
            .import
            .as_ref()
            .is_some_and(|progress| progress.run == run)
        {
            bridge.import_cancel = None;
        }
    }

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
            let opened = self
                .dispatch_quietly(ardia_state::Action::NewTab {
                    window: window.clone(),
                    tab: ardia_state::actions::NewTab {
                        url: Some(url.clone()),
                        profile: Some(profile.clone()),
                        background: true,
                        after: after.clone(),
                        ..ardia_state::actions::NewTab::default()
                    },
                })
                .and_then(|o| o.tab);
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

#[cfg(test)]
#[path = "import_run_cases.rs"]
mod cases;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::import_readers::fixture;

    fn chrome_plan(kinds: &[&str]) -> ImportPlan {
        ImportPlan {
            source_id: "chrome".into(),
            source_name: "Chrome".into(),
            profiles: vec![ImportBrowserProfile {
                id: "Default".into(),
                name: "Person".into(),
                path: fixture("home/Library/Application Support/Google/Chrome/Default")
                    .display()
                    .to_string(),
                email: None,
                is_default: true,
                ..Default::default()
            }],
            kinds: kinds.iter().map(|k| (*k).to_owned()).collect(),
            target: None,
            file: None,
            ..Default::default()
        }
    }

    #[test]
    fn a_chromium_profile_reads_bookmarks_history_and_extensions_without_unlocking() {
        let plan = chrome_plan(&["bookmarks", "history", "extensions"]);
        assert!(!needs_unlock(&plan));
        let read = read_plan(&plan, None, &AtomicBool::new(false)).unwrap();
        assert_eq!(read.len(), 1);
        assert!(read[0].bookmarks.as_ref().is_some_and(Result::is_ok));
        #[cfg(target_os = "macos")]
        assert!(
            read[0]
                .history
                .as_ref()
                .is_some_and(|h| h.as_ref().is_ok_and(|h| !h.is_empty()))
        );
        assert!(read[0].extensions.is_some());
        assert!(read[0].passwords.is_none() && read[0].cookies.is_none());
    }

    #[test]
    fn a_profile_is_read_for_the_files_it_has_now() {
        let empty = tempfile::tempdir().unwrap();
        let mut plan = chrome_plan(&["bookmarks", "history"]);
        plan.profiles[0].kinds = vec!["bookmarks".into()];
        plan.profiles.push(ImportBrowserProfile {
            id: "Profile 1".into(),
            name: "Other".into(),
            path: empty.path().display().to_string(),
            kinds: vec!["extensions".into()],
            ..Default::default()
        });
        let read = read_plan(&plan, None, &AtomicBool::new(false)).unwrap();
        assert_eq!(read.len(), 2);
        assert!(read[1].bookmarks.is_none() && read[1].history.is_none());
        assert!(read[0].bookmarks.as_ref().is_some_and(Result::is_ok));
        assert!(read[0].history.is_some());
    }

    #[test]
    fn encrypted_kinds_ask_to_unlock() {
        assert!(needs_unlock(&chrome_plan(&["bookmarks", "passwords"])));
        assert!(needs_unlock(&chrome_plan(&["cookies"])));
        assert!(!needs_unlock(&chrome_plan(&["history"])));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn the_safari_export_brings_bookmarks_history_and_passwords() {
        let plan = ImportPlan {
            source_id: SAFARI_EXPORT.into(),
            source_name: "Safari".into(),
            profiles: Vec::new(),
            kinds: vec!["bookmarks".into(), "history".into(), "passwords".into()],
            target: None,
            file: Some(fixture("safari/Safari Export.zip").display().to_string()),
            ..Default::default()
        };
        let read = read_plan(&plan, None, &AtomicBool::new(false)).unwrap();
        assert!(read[0].bookmarks.as_ref().is_some_and(Result::is_ok));
        assert!(
            read[0]
                .history
                .as_ref()
                .is_some_and(|h| h.as_ref().is_ok_and(|h| !h.is_empty()))
        );
        assert!(
            read[0]
                .passwords
                .as_ref()
                .is_some_and(|p| p.as_ref().is_ok_and(|p| !p.is_empty()))
        );
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn safari_direct_reads_the_library_folder() {
        let plan = ImportPlan {
            source_id: SAFARI.into(),
            source_name: "Safari".into(),
            kinds: vec!["bookmarks".into(), "history".into()],
            ..ImportPlan::default()
        };
        let read = read_plan(&plan, Some(&fixture("home")), &AtomicBool::new(false)).unwrap();
        assert!(read[0].bookmarks.as_ref().is_some_and(Result::is_ok));
        assert!(read[0].history.as_ref().is_some_and(Result::is_ok));
        let missing = read_plan(&plan, Some(&fixture("nowhere")), &AtomicBool::new(false));
        assert_eq!(
            missing.err().as_deref(),
            Some(crate::import_readers::safari::FULL_DISK_ACCESS_NEEDED)
        );
    }

    fn coordinator(setup: impl FnOnce(&ardia_engine::MockBrowserEngine)) -> Arc<AppCoordinator> {
        let store = Arc::new(ardia_state::BrowserStore::in_memory(
            ardia_state::BrowserState::from_session(
                ardia_state::persistence::session::SessionData::fresh(
                    ardia_state::persistence::session::LoadOptions::default(),
                ),
                1_795_000_000_000,
            ),
            ardia_state::ids::IdGen::with_launch("import"),
        ));
        let engine = ardia_engine::MockBrowserEngine::started();
        setup(&engine);
        let engine: Arc<dyn ardia_engine::BrowserEngine> = Arc::new(engine);
        let app = AppCoordinator::new(store, engine, crate::CoordinatorConfig::default());
        app.start();
        app.pump();
        app
    }

    fn apply(app: &AppCoordinator, plan: ImportPlan, read: Vec<ReadProfile>) -> u64 {
        let _serial = crate::telemetry::test_client::serial();
        apply_under(app, plan, read, ardia_telemetry::consent_now())
    }

    fn apply_under(
        app: &AppCoordinator,
        plan: ImportPlan,
        read: Vec<ReadProfile>,
        consent: Option<ardia_telemetry::Consent>,
    ) -> u64 {
        let run = app.begin_import(
            &plan.source_name,
            stages_for(&ImportRequest {
                source: plan.source_id.clone(),
                data: plan.kinds.clone(),
            }),
        );
        app.update_import(run, |progress| start_stages(&mut progress.stages));
        let cancel = Arc::new(AtomicBool::new(false));
        app.apply_import(run, &cancel, plan, Ok(read), consent);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while !app.import_progress().is_some_and(|p| p.finished) {
            assert!(std::time::Instant::now() < deadline, "the import finishes");
            app.pump();
            app.poll_parked();
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        run
    }

    fn history_read(rows: usize) -> Vec<ReadProfile> {
        vec![ReadProfile {
            history: Some(Ok((0..rows)
                .map(|n| HistoryEntry {
                    url: format!("https://h{n}.example/"),
                    title: String::new(),
                    visits: 1,
                    last_visit_ms: 1.0,
                })
                .collect())),
            ..ReadProfile::default()
        }]
    }

    #[test]
    fn history_counts_only_what_the_engine_accepted() {
        let app = coordinator(|engine| {
            engine.set_service_handler("ac_history_import", |_, _| {
                Err(ardia_engine::EngineError::Failed("disk full".into()))
            });
        });
        apply(&app, chrome_plan(&["history"]), history_read(3));
        let stage = app
            .import_progress()
            .unwrap()
            .stage("history")
            .cloned()
            .unwrap();
        assert_eq!(stage.done, 0);
        assert!(matches!(stage.state, StageState::Failed(_)));

        let app = coordinator(|engine| {
            engine.set_service_handler("ac_history_import", |_, _| Ok(json!({ "ok": true })));
        });
        apply(&app, chrome_plan(&["history"]), history_read(3));
        let stage = app
            .import_progress()
            .unwrap()
            .stage("history")
            .cloned()
            .unwrap();
        assert_eq!((stage.done, stage.state), (3, StageState::Done));
    }

    fn arc_plan(spaces: &[&str]) -> ImportPlan {
        ImportPlan {
            source_id: "arc".into(),
            source_name: "Arc".into(),
            profiles: vec![ImportBrowserProfile {
                id: "Default".into(),
                name: "Default".into(),
                path: fixture("home/Library/Application Support/Arc/User Data/Default")
                    .display()
                    .to_string(),
                is_default: true,
                ..Default::default()
            }],
            kinds: vec!["tabs".into(), "spaces".into(), "pinnedTabs".into()],
            spaces: spaces.iter().map(|s| (*s).to_owned()).collect(),
            ..Default::default()
        }
    }

    #[test]
    fn arc_spaces_become_profiles_with_their_pinned_and_open_tabs() {
        let home = fixture("home");
        let sidebar =
            crate::import_readers::arc_sidebar::load(&home.join("Library/Application Support/Arc"))
                .expect("the fixture sidebar");
        let ids: Vec<String> = sidebar
            .spaces
            .iter()
            .filter(|s| s.profile_id == "Default")
            .map(|s| s.id.clone())
            .collect();
        assert!(ids.len() >= 2, "{ids:?}");
        let plan = arc_plan(&[&ids[0], &ids[1]]);
        let read = read_plan_reading(
            &plan,
            Some(&home),
            &AtomicBool::new(false),
            None,
            false,
            &|| None,
        )
        .unwrap();
        let spaces = read[0].spaces.as_ref().unwrap().as_ref().unwrap();
        assert_eq!(spaces.len(), 2);
        let app = coordinator(|_| {});
        let before = app.store().snapshot().profile_order.len();
        apply(&app, plan, read);
        let state = app.store().snapshot();
        assert_eq!(
            state.profile_order.len(),
            before + 1,
            "the second space gets its own profile"
        );
        let rows = state
            .tabs
            .values()
            .filter(|t| t.pin == Some(ardia_state::model::TabPin::Row))
            .count();
        assert!(rows > 0, "pinned tabs come over as pinned rows");
        assert!(state.groups.values().any(|g| g.name == "Imported"));
        let tabs = app
            .import_progress()
            .unwrap()
            .stage("tabs")
            .cloned()
            .unwrap();
        assert_eq!(tabs.state, StageState::Done);
        assert!(tabs.done > 0);

        let one = arc_plan(&[&ids[0]]);
        let read = read_plan_reading(
            &one,
            Some(&home),
            &AtomicBool::new(false),
            None,
            false,
            &|| None,
        )
        .unwrap();
        assert_eq!(read[0].spaces.as_ref().unwrap().as_ref().unwrap().len(), 1);
    }

    #[test]
    fn the_arc_folder_keeps_every_part_of_a_nested_profile_id() {
        let arc = PathBuf::from("arc-root");
        let mut plan = arc_plan(&[]);
        for id in ["Default", "Nested/Profile 1"] {
            plan.profiles[0].id = id.to_owned();
            plan.profiles[0].path = arc.join("User Data").join(id).display().to_string();
            assert_eq!(arc_folder_of_plan(&plan, None), Some(arc.clone()), "{id}");
        }
        plan.profiles[0].id = "Nested/Profile 1".to_owned();
        plan.profiles[0].path = arc.join("User Data/Other").display().to_string();
        assert_eq!(arc_folder_of_plan(&plan, None), None);
    }

    #[test]
    fn arc_on_windows_reads_its_sidebar_and_extras_from_the_store_package() {
        use crate::import_readers::{WINDOWS_ARC_FOLDER, copy_tree};
        let windows = tempfile::tempdir().unwrap();
        let arc = windows.path().join(WINDOWS_ARC_FOLDER);
        copy_tree(&fixture("home/Library/Application Support/Arc"), &arc);
        let ids: Vec<String> = crate::import_readers::arc_sidebar::load(&arc)
            .expect("the copied sidebar")
            .spaces
            .into_iter()
            .filter(|s| s.profile_id == "Default")
            .map(|s| s.id)
            .collect();
        let mut plan = arc_plan(&[&ids[0]]);
        plan.profiles[0].path = arc.join("User Data/Default").display().to_string();
        plan.kinds
            .extend(["favorites", "linkRules", "archive"].map(str::to_owned));
        let elsewhere = tempfile::tempdir().unwrap();
        for home in [Some(elsewhere.path()), None] {
            let read =
                read_plan_reading(&plan, home, &AtomicBool::new(false), None, false, &|| None)
                    .unwrap();
            let spaces = read[0].spaces.as_ref().unwrap().as_ref().unwrap();
            assert_eq!(spaces.len(), 1);
            assert!(spaces[0].pinned_count() > 0);
            assert!(matches!(read[0].arc_routing, Some(Ok(_))));
            assert!(matches!(read[0].arc_archive, Some(Ok(_))));
        }
    }

    #[test]
    fn chrome_import_skips_empty_windows_and_respects_tab_sharing() {
        for shared in [false, true] {
            let app = coordinator(|_| {});
            app.dispatch_quietly(ardia_state::Action::UpdateSettings {
                patch: ardia_state::settings::SettingsPatch::new()
                    .set("shareTabsAcrossWindows", shared),
                from_sync: false,
            })
            .unwrap();
            let tabs = [
                "chrome://newtab/",
                "https://a.example/",
                "file:///local",
                "https://b.example/",
            ]
            .into_iter()
            .enumerate()
            .map(|(window_index, url)| ImportedTab {
                window_index,
                url: url.to_owned(),
                ..ImportedTab::default()
            })
            .collect();
            apply(
                &app,
                chrome_plan(&["tabs"]),
                vec![ReadProfile {
                    tabs: Some(Ok(tabs)),
                    ..ReadProfile::default()
                }],
            );
            assert_eq!(
                app.store().snapshot().window_order.len(),
                if shared { 1 } else { 2 }
            );
            assert_eq!(
                app.import_progress().unwrap().stage("tabs").unwrap().done,
                2
            );
        }
    }

    #[test]
    fn chrome_selects_the_mirrored_pin_in_the_new_window() {
        let app = coordinator(|_| {});
        let tabs = (0..2)
            .flat_map(|window_index| {
                [
                    ImportedTab {
                        window_index,
                        url: "https://pin.example/".into(),
                        pinned: true,
                        active: window_index == 1,
                        ..ImportedTab::default()
                    },
                    ImportedTab {
                        window_index,
                        url: format!("https://example.com/{window_index}"),
                        active: window_index == 0,
                        ..ImportedTab::default()
                    },
                ]
            })
            .collect();
        apply(
            &app,
            chrome_plan(&["tabs"]),
            vec![ReadProfile {
                tabs: Some(Ok(tabs)),
                ..ReadProfile::default()
            }],
        );
        let state = app.store().snapshot();
        assert_eq!(state.window_order.len(), 2);
        let window = &state.windows[&state.window_order[1]];
        assert_eq!(window.tab_ids.len(), 2);
        let active = &window.active_tab_ids[&window.profile_id];
        assert_eq!(state.tabs[active].url, "https://pin.example/");
        assert!(state.tabs[active].is_pinned());
        assert_eq!(
            app.import_progress().unwrap().stage("tabs").unwrap().done,
            3
        );
    }

    #[test]
    fn chrome_import_keeps_a_hundred_tabs_in_five_windows() {
        let app = coordinator(|_| {});
        let original = main_window(&app);
        let tabs = (0..5)
            .flat_map(|window_index| {
                (0..20).map(move |index| ImportedTab {
                    url: if index == 0 {
                        "https://shared.example/".into()
                    } else {
                        format!("https://example.com/{window_index}/{index}")
                    },
                    window_index,
                    active: index == 7,
                    ..ImportedTab::default()
                })
            })
            .collect::<Vec<_>>();
        for _ in 0..2 {
            apply(
                &app,
                chrome_plan(&["tabs"]),
                vec![ReadProfile {
                    tabs: Some(Ok(tabs.clone())),
                    ..ReadProfile::default()
                }],
            );
            let state = app.store().snapshot();
            assert_eq!(state.window_order.len(), 5);
            assert_eq!(state.window_order[0], original);
            for (index, id) in state.window_order.iter().enumerate() {
                let window = &state.windows[id];
                let urls = window
                    .tab_ids
                    .iter()
                    .map(|id| state.tabs[id].url.as_str())
                    .filter(|url| !url.is_empty())
                    .collect::<Vec<_>>();
                let expected = &tabs[index * 20..][..20];
                assert_eq!(
                    urls,
                    expected.iter().map(|t| t.url.as_str()).collect::<Vec<_>>()
                );
                if index != 0 {
                    assert_eq!(window.tab_ids.len(), 20);
                    let active = &window.active_tab_ids[&window.profile_id];
                    assert_eq!(state.tabs[active].url, expected[7].url);
                }
            }
        }
    }

    #[test]
    fn chromium_sessions_bring_open_tabs() {
        let plan = chrome_plan(&["tabs"]);
        let read = read_plan(&plan, None, &AtomicBool::new(false)).unwrap();
        let tabs = read[0].tabs.as_ref().unwrap().as_ref().unwrap();
        assert_eq!(tabs.len(), 5);
        let app = coordinator(|_| {});
        apply(&app, plan, read);
        let stage = app
            .import_progress()
            .unwrap()
            .stage("tabs")
            .cloned()
            .unwrap();
        assert_eq!(stage.state, StageState::Done);
        assert_eq!(stage.done, 5);
        let state = app.store().snapshot();
        assert_eq!(state.window_order.len(), 2);
        assert_eq!(state.groups.len(), 1);
        let group = state.groups.values().next().unwrap();
        assert_eq!(group.name, "Research");
        assert_eq!(group.color, Some(ardia_state::groups::GroupColor::Green));
        assert!(group.collapsed);
        assert_eq!(group.window_id, state.window_order[0]);
        assert_eq!(group.tab_ids.len(), 1);
        assert_eq!(
            state.tabs[&group.tab_ids[0]].url,
            "https://docs.example.com/"
        );
    }

    #[test]
    fn chrome_reimport_extends_the_same_group_in_its_original_window() {
        let app = coordinator(|_| {});
        let read = |count| ReadProfile {
            tabs: Some(Ok((0..count)
                .map(|index| ImportedTab {
                    url: format!("https://example.com/{index}"),
                    group_id: Some(if index == 0 { "a" } else { "b" }.into()),
                    window_index: if index == 0 { 0 } else { 1 },
                    ..ImportedTab::default()
                })
                .collect())),
            tab_groups: ["a", "b"]
                .map(|id| ImportedTabGroup {
                    id: id.into(),
                    title: "Work".into(),
                    color: "blue".into(),
                    collapsed: false,
                })
                .into(),
            ..ReadProfile::default()
        };
        apply(&app, chrome_plan(&["tabs"]), vec![read(2)]);
        let before = app.store().snapshot();
        let original = before
            .groups
            .values()
            .find(|g| before.tabs[&g.tab_ids[0]].url.ends_with("/1"))
            .unwrap();
        for _ in 0..2 {
            apply(&app, chrome_plan(&["tabs"]), vec![read(3)]);
            let state = app.store().snapshot();
            assert_eq!(state.groups.len(), 2);
            assert_eq!(state.window_order.len(), 2);
            let group = &state.groups[&original.id];
            assert_eq!(group.window_id, original.window_id);
            assert_eq!(group.tab_ids.len(), 2);
            assert_eq!(group.tab_ids[0], original.tab_ids[0]);
            assert_eq!(state.tabs[&group.tab_ids[1]].url, "https://example.com/2");
        }
    }

    #[test]
    fn chrome_groups_keep_loose_tabs_in_place_and_do_not_merge_by_name() {
        let app = coordinator(|_| {});
        let tabs = [None, Some("a"), Some("a"), None, Some("b"), None]
            .into_iter()
            .enumerate()
            .map(|(index, group)| ImportedTab {
                url: format!("https://example.com/{index}"),
                group_id: group.map(str::to_owned),
                ..ImportedTab::default()
            })
            .collect::<Vec<_>>();
        let read = || ReadProfile {
            tabs: Some(Ok(tabs.clone())),
            tab_groups: ["a", "b"]
                .map(|id| ImportedTabGroup {
                    id: id.to_owned(),
                    title: "Work".into(),
                    color: "blue".into(),
                    collapsed: false,
                })
                .into(),
            ..ReadProfile::default()
        };
        for _ in 0..2 {
            apply(&app, chrome_plan(&["tabs"]), vec![read()]);
            let state = app.store().snapshot();
            assert_eq!(state.window_order.len(), 1);
            let window = &state.windows[&state.window_order[0]];
            let ids = window
                .tab_ids
                .iter()
                .filter(|id| !state.tabs[*id].url.is_empty())
                .cloned()
                .collect::<Vec<_>>();
            assert_eq!(ids.len(), tabs.len());
            for (id, tab) in ids.iter().zip(&tabs) {
                assert_eq!(state.tabs[id].url, tab.url);
            }
            assert_eq!(state.groups.len(), 2);
            for members in [&ids[1..3], &ids[4..5]] {
                assert!(state.groups.values().any(|group| group.name == "Work"
                    && group.tab_ids == members
                    && !group.collapsed));
            }
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn firefox_and_zen_profiles_read_like_the_old_importer() {
        let root = fixture("home/Library/Application Support/Firefox");
        let firefox = crate::import::definition("firefox").unwrap();
        let profiles = crate::import::firefox_profiles(firefox, &root);
        let default = profiles.iter().find(|p| p.is_default).unwrap().clone();
        let plan = ImportPlan {
            source_id: "firefox".into(),
            source_name: "Firefox".into(),
            profiles: vec![default],
            kinds: ["bookmarks", "history", "tabs", "passwords", "cookies"]
                .iter()
                .map(|k| (*k).to_owned())
                .collect(),
            ..Default::default()
        };
        assert!(needs_unlock(&plan));
        let read = read_plan(&plan, None, &AtomicBool::new(false)).unwrap();
        assert_eq!(
            read[0]
                .bookmarks
                .as_ref()
                .unwrap()
                .as_ref()
                .unwrap()
                .link_count(),
            4
        );
        assert_eq!(read[0].history.as_ref().unwrap().as_ref().unwrap().len(), 4);
        assert_eq!(read[0].tabs.as_ref().unwrap().as_ref().unwrap().len(), 3);
        assert_eq!(
            read[0].passwords.as_ref().unwrap().as_ref().unwrap().len(),
            2
        );
        assert_eq!(read[0].cookies.as_ref().unwrap().as_ref().unwrap().len(), 6);

        let zen_root = fixture("home/Library/Application Support/zen");
        let zen = crate::import::definition("zen").unwrap();
        let zen_profiles = crate::import::firefox_profiles(zen, &zen_root);
        let main = zen_profiles.iter().find(|p| p.is_default).unwrap().clone();
        assert_eq!(main.spaces.len(), 2);
        let plan = ImportPlan {
            source_id: "zen".into(),
            source_name: "Zen".into(),
            profiles: vec![main],
            kinds: vec![
                "tabs".into(),
                "spaces".into(),
                "pinnedTabs".into(),
                "favorites".into(),
            ],
            ..Default::default()
        };
        let read = read_plan(&plan, None, &AtomicBool::new(false)).unwrap();
        assert_eq!(read[0].spaces.as_ref().unwrap().as_ref().unwrap().len(), 2);
        assert!(read[0].favorites.is_some());
    }

    #[test]
    fn dia_asks_dia_for_open_and_pinned_tabs_and_keeps_folderless_profiles() {
        use crate::import_readers::dia_tabs;
        let windows: Vec<dia_tabs::ScriptWindow> = serde_json::from_slice(
            &std::fs::read(fixture("dia/applescript-windows.json")).unwrap(),
        )
        .unwrap();
        let result = dia_tabs::build(&windows);
        let user_data = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(user_data.path().join("Default")).unwrap();
        std::fs::write(user_data.path().join("Default/Preferences"), "{}").unwrap();
        std::fs::write(
            user_data.path().join("Local State"),
            r#"{"profile":{"info_cache":{"Default":{"name":"Personal"}}}}"#,
        )
        .unwrap();
        let plan = ImportPlan {
            source_id: "dia".into(),
            source_name: "Dia".into(),
            profiles: vec![ImportBrowserProfile {
                id: "Default".into(),
                name: "Personal".into(),
                path: user_data.path().join("Default").display().to_string(),
                is_default: true,
                ..Default::default()
            }],
            kinds: vec!["tabs".into(), "pinnedTabs".into()],
            ..Default::default()
        };
        let read = read_plan_reading(&plan, None, &AtomicBool::new(false), None, true, &|| {
            Some(Ok(result.clone()))
        })
        .unwrap();
        let personal = read[0].tabs.as_ref().unwrap().as_ref().unwrap();
        assert!(personal.iter().any(|t| t.pinned));
        assert!(personal.iter().any(|t| !t.pinned));
        assert_eq!(
            read.len(),
            2,
            "Dia's Work profile has no folder and comes over as a new profile"
        );
        assert_eq!(read[1].name, "Work");
        let refused = read_plan_reading(&plan, None, &AtomicBool::new(false), None, true, &|| {
            Some(Err(format!("{DIA_NOT_BROUGHT} Dia didn't answer.")))
        })
        .unwrap();
        assert!(refused[0].tabs.as_ref().unwrap().is_err());
    }

    #[cfg(target_os = "macos")]
    fn dia_plan(kinds: &[&str], without_key: bool) -> ImportPlan {
        ImportPlan {
            source_id: "dia".into(),
            source_name: "Dia".into(),
            profiles: vec![ImportBrowserProfile {
                id: "Default".into(),
                name: "Personal".into(),
                path: fixture("home/Library/Application Support/Dia/User Data/Default")
                    .display()
                    .to_string(),
                is_default: true,
                dia_sidebar: true,
                tabs_need_key: true,
                ..Default::default()
            }],
            kinds: kinds.iter().map(|k| (*k).to_owned()).collect(),
            without_key,
            ..Default::default()
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn dia_reads_its_sidebar_file_with_the_key_and_asks_dia_without_it() {
        use std::sync::atomic::AtomicUsize;
        let asked = AtomicUsize::new(0);
        let reader = || {
            asked.fetch_add(1, Ordering::SeqCst);
            Some(Ok(crate::import_readers::dia_tabs::DiaTabsResult::default()))
        };
        let key = crate::import_readers::chromium_secrets::derive_key(b"ardia-fixture-secret");
        let plan = dia_plan(&["tabs", "pinnedTabs", "favorites"], false);
        let read = read_plan_reading(
            &plan,
            None,
            &AtomicBool::new(false),
            Some(key),
            true,
            &reader,
        )
        .unwrap();
        let (spaces, primary) = read[0]
            .dia_spaces
            .clone()
            .expect("the sidebar file was read");
        assert!(!spaces.is_empty());
        assert_eq!(primary.as_deref(), Some("space-home"));
        assert!(read[0].dia.file && !read[0].dia.apple_script);
        assert_eq!(
            asked.load(Ordering::SeqCst),
            0,
            "Dia isn't asked when its file reads"
        );

        let skipped = dia_plan(&["tabs", "pinnedTabs", "favorites"], true);
        let read = read_plan_reading(&skipped, None, &AtomicBool::new(false), None, true, &reader)
            .unwrap();
        assert!(read[0].dia_spaces.is_none());
        assert!(read[0].dia.apple_script);
        assert!(read[0].refused.contains(&"favorites"));
        assert!(read[0].notes.iter().any(|n| n == FAVORITES_LOCKED));
        assert_eq!(asked.load(Ordering::SeqCst), 1);

        let wrong = crate::import_readers::chromium_secrets::derive_key(b"nope");
        let read = read_plan_reading(
            &plan,
            None,
            &AtomicBool::new(false),
            Some(wrong),
            true,
            &reader,
        )
        .unwrap();
        assert!(read[0].dia.unreadable && read[0].dia.apple_script);
        assert!(read[0].notes.iter().any(|n| n == SIDEBAR_UNREAD));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn dia_sidebar_spaces_become_profiles_with_nested_groups() {
        let key = crate::import_readers::chromium_secrets::derive_key(b"ardia-fixture-secret");
        let plan = dia_plan(&["tabs", "pinnedTabs", "favorites"], false);
        let read = read_plan_reading(
            &plan,
            None,
            &AtomicBool::new(false),
            Some(key),
            true,
            &|| None,
        )
        .unwrap();
        let app = coordinator(|_| {});
        apply(&app, plan, read);
        let state = app.store().snapshot();
        let research = state
            .groups
            .values()
            .find(|g| g.name == "Research")
            .expect("Dia's open group");
        let sources = state
            .groups
            .values()
            .find(|g| g.name == "Sources")
            .expect("its nested folder");
        assert_eq!(sources.parent_id.as_ref(), Some(&research.id));
        assert!(!research.pinned);
    }

    fn dia_group(title: &str, urls: &[&str]) -> PinNode {
        PinNode {
            title: title.into(),
            children: urls
                .iter()
                .map(|url| PinNode {
                    title: (*url).into(),
                    url: Some((*url).into()),
                    ..PinNode::default()
                })
                .collect(),
            ..PinNode::default()
        }
    }

    fn dia_profile_read(name: &str, folder: &str, groups: Vec<PinNode>) -> ReadProfile {
        ReadProfile {
            name: name.into(),
            dia_spaces: Some((
                vec![SpaceSuggestion {
                    id: format!("dia-{folder}"),
                    name: "Space 1".into(),
                    profile_id: folder.into(),
                    open_groups: groups,
                    ..SpaceSuggestion::default()
                }],
                Some(format!("dia-{folder}")),
            )),
            dia: DiaOutcome {
                source: true,
                file: true,
                ..DiaOutcome::default()
            },
            ..ReadProfile::default()
        }
    }

    fn group_urls(
        state: &ardia_state::BrowserState,
        group: &ardia_state::groups::TabGroup,
    ) -> Vec<String> {
        group
            .tab_ids
            .iter()
            .filter_map(|id| state.tabs.get(id))
            .map(|t| t.url.clone())
            .collect()
    }

    fn import_replacing_on_ask(
        app: &AppCoordinator,
        plan: ImportPlan,
        read: Vec<ReadProfile>,
        mut while_asked: impl FnMut(&AppCoordinator),
    ) -> usize {
        app.hold_confirmations();
        let run = app.begin_import(
            &plan.source_name,
            stages_for(&ImportRequest {
                source: plan.source_id.clone(),
                data: plan.kinds.clone(),
            }),
        );
        app.apply_import_after_asking(
            run,
            Arc::new(AtomicBool::new(false)),
            plan,
            Ok(read),
            ardia_telemetry::consent_now(),
        );
        let mut asked = 0;
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while !app.import_progress().is_some_and(|p| p.finished) {
            assert!(std::time::Instant::now() < deadline, "the import finishes");
            if app.held_confirmations() > 0 {
                asked += app.held_confirmations();
                while_asked(app);
                app.answer_held_confirmations(cfg!(target_os = "linux"));
                app.hold_confirmations();
            }
            app.pump();
            app.poll_parked();
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        asked
    }

    fn group_home(state: &ardia_state::BrowserState, name: &str) -> ProfileId {
        state
            .groups
            .values()
            .find(|g| g.name == name)
            .map(|g| g.profile_id.clone())
            .unwrap_or_else(|| panic!("the {name} group came over"))
    }

    fn dia_tabs_into(target: Option<ProfileId>) -> ImportPlan {
        ImportPlan {
            source_id: "dia".into(),
            source_name: "Dia".into(),
            kinds: vec!["tabs".into(), "pinnedTabs".into()],
            target,
            ..ImportPlan::default()
        }
    }

    fn made_profile(app: &AppCoordinator, name: &str) -> ProfileId {
        app.dispatch_action(ardia_state::Action::CreateProfile {
            name: name.into(),
            color: None,
            icon: None,
        })
        .unwrap()
        .profile
        .expect("a new profile")
    }

    fn main_window(app: &AppCoordinator) -> ardia_state::WindowId {
        let state = app.store().snapshot();
        state
            .focus_order
            .iter()
            .find(|id| {
                state
                    .window(id.as_str())
                    .is_some_and(|w| w.kind == ardia_state::windows::WindowKind::Main)
            })
            .cloned()
            .expect("a main window")
    }

    fn alpha_then_work() -> Vec<ReadProfile> {
        vec![
            dia_profile_read(
                "Alpha",
                "Default",
                vec![dia_group("Studio", &["https://studio.example/"])],
            ),
            dia_profile_read(
                "Work",
                "Profile 1",
                vec![dia_group("Desk", &["https://desk.example/"])],
            ),
        ]
    }

    #[test]
    fn switching_profiles_while_asked_keeps_the_profile_the_import_fills_first() {
        let _serial = crate::telemetry::test_client::serial();
        let app = coordinator(|_| {});
        let starter = app.store().snapshot().last_active_profile();
        let work = made_profile(&app, "Work");
        let window = main_window(&app);
        let asked = import_replacing_on_ask(&app, dia_tabs_into(None), alpha_then_work(), |app| {
            app.dispatch_action(ardia_state::Action::SwitchProfile {
                window: window.clone(),
                profile: work.clone(),
            })
            .unwrap();
            assert_eq!(app.store().snapshot().last_active_profile(), work);
        });
        assert_eq!(asked, 1, "Dia's Work asks about Ardia's Work");
        let state = app.store().snapshot();
        assert_eq!(group_home(&state, "Studio"), starter);
        assert_eq!(group_home(&state, "Desk"), work);
    }

    #[test]
    fn a_first_profile_deleted_while_asked_hands_over_without_merging() {
        let _serial = crate::telemetry::test_client::serial();
        let app = coordinator(|_| {});
        let starter = app.store().snapshot().last_active_profile();
        let work = made_profile(&app, "Work");
        let window = main_window(&app);
        let asked = import_replacing_on_ask(&app, dia_tabs_into(None), alpha_then_work(), |app| {
            app.dispatch_action(ardia_state::Action::SwitchProfile {
                window: window.clone(),
                profile: work.clone(),
            })
            .unwrap();
            app.dispatch_action(ardia_state::Action::DeleteProfile {
                profile: starter.clone(),
            })
            .unwrap();
        });
        assert_eq!(asked, 1);
        let state = app.store().snapshot();
        assert_eq!(group_home(&state, "Studio"), work);
        let desk = group_home(&state, "Desk");
        assert_ne!(
            desk, work,
            "Dia's Work doesn't merge into the profile filled first"
        );
        assert!(state.profile(desk.as_str()).is_some());
    }

    #[test]
    fn importing_again_into_the_starter_offers_the_imported_profile_of_the_same_name() {
        let _serial = crate::telemetry::test_client::serial();
        let app = coordinator(|_| {});
        let starter = app.store().snapshot().profile_order[0].clone();
        let taken = app
            .store()
            .snapshot()
            .profile(starter.as_str())
            .unwrap()
            .name
            .clone();
        let imported = made_profile(&app, &taken);
        let read = vec![
            dia_profile_read(
                "Work",
                "Default",
                vec![dia_group("Inbox", &["https://mail.example/"])],
            ),
            dia_profile_read(
                &taken,
                "Profile 1",
                vec![dia_group("Reading", &["https://one.example/"])],
            ),
        ];
        let asked =
            import_replacing_on_ask(&app, dia_tabs_into(Some(starter.clone())), read, |_| {});
        assert_eq!(asked, 1, "the imported {taken} is offered for replacing");
        let state = app.store().snapshot();
        assert_eq!(group_home(&state, "Inbox"), starter);
        assert_eq!(group_home(&state, "Reading"), imported);
        assert_eq!(state.profile_order.len(), 2, "no third profile is made");
    }

    #[test]
    fn two_dia_profiles_land_in_two_profiles_with_their_groups_whole() {
        let _serial = crate::telemetry::test_client::serial();
        let app = coordinator(|_| {});
        let starter = app.store().snapshot().profile_order.clone();
        assert_eq!(starter.len(), 1);
        assert_eq!(
            app.store()
                .snapshot()
                .profile(starter[0].as_str())
                .unwrap()
                .name,
            "Personal"
        );
        let plan = ImportPlan {
            source_id: "dia".into(),
            source_name: "Dia".into(),
            kinds: vec!["tabs".into(), "pinnedTabs".into()],
            target: Some(starter[0].clone()),
            ..ImportPlan::default()
        };
        let read = vec![
            dia_profile_read(
                "Work",
                "Default",
                vec![
                    dia_group(
                        "Inbox",
                        &[
                            "https://mail.example/",
                            "https://calendar.example/",
                            "https://docs.example/",
                        ],
                    ),
                    dia_group("Launch", &["https://tracker.example/"]),
                ],
            ),
            dia_profile_read(
                "Personal",
                "Profile 1",
                vec![
                    dia_group(
                        "Reading",
                        &[
                            "https://one.example/",
                            "https://two.example/",
                            "https://three.example/",
                        ],
                    ),
                    dia_group("Trips", &["https://mail.example/", "https://maps.example/"]),
                ],
            ),
        ];
        import_replacing_on_ask(&app, plan, read, |_| {});
        let state = app.store().snapshot();
        let work = group_home(&state, "Inbox");
        let personal = group_home(&state, "Reading");
        assert_ne!(
            work, personal,
            "Dia's Work and Personal profiles stay apart in Ardia"
        );
        let groups_of = |profile: &ProfileId| {
            let mut found: Vec<(String, Vec<String>)> = state
                .groups
                .values()
                .filter(|g| &g.profile_id == profile)
                .map(|g| (g.name.clone(), group_urls(&state, g)))
                .collect();
            found.sort();
            found
        };
        let owned = |urls: &[&str]| urls.iter().map(|u| (*u).to_owned()).collect::<Vec<_>>();
        assert_eq!(
            groups_of(&work),
            vec![
                (
                    "Inbox".to_owned(),
                    owned(&[
                        "https://mail.example/",
                        "https://calendar.example/",
                        "https://docs.example/",
                    ])
                ),
                ("Launch".to_owned(), owned(&["https://tracker.example/"])),
            ]
        );
        assert_eq!(
            groups_of(&personal),
            vec![
                (
                    "Reading".to_owned(),
                    owned(&[
                        "https://one.example/",
                        "https://two.example/",
                        "https://three.example/",
                    ])
                ),
                (
                    "Trips".to_owned(),
                    owned(&["https://mail.example/", "https://maps.example/"])
                ),
            ]
        );
    }

    #[test]
    fn nested_pinned_folders_keep_their_parents() {
        let space = SpaceSuggestion {
            id: "s".into(),
            name: "S".into(),
            pinned: vec![PinNode {
                title: "Outer".into(),
                children: vec![
                    PinNode {
                        title: "A".into(),
                        url: Some("https://a.example/".into()),
                        ..PinNode::default()
                    },
                    PinNode {
                        title: "Inner".into(),
                        children: vec![PinNode {
                            title: "B".into(),
                            url: Some("https://b.example/".into()),
                            ..PinNode::default()
                        }],
                        ..PinNode::default()
                    },
                ],
                ..PinNode::default()
            }],
            ..SpaceSuggestion::default()
        };
        let app = coordinator(|_| {});
        let profile = app.store().snapshot().last_active_profile();
        let (tabs, _) = app.import_space(&profile, &space);
        assert_eq!(tabs, 2);
        let state = app.store().snapshot();
        let outer = state.groups.values().find(|g| g.name == "Outer").unwrap();
        let inner = state.groups.values().find(|g| g.name == "Inner").unwrap();
        assert!(outer.pinned);
        assert_eq!(inner.parent_id.as_ref(), Some(&outer.id));
        assert_eq!(inner.tab_ids.len(), 1);
    }

    #[test]
    fn arc_rules_archive_and_theme_come_over() {
        let home = fixture("home");
        let mut plan = arc_plan(&[]);
        plan.kinds = vec![
            "tabs".into(),
            "spaces".into(),
            "pinnedTabs".into(),
            "linkRules".into(),
            "archive".into(),
        ];
        let read = read_plan_reading(
            &plan,
            Some(&home),
            &AtomicBool::new(false),
            None,
            false,
            &|| None,
        )
        .unwrap();
        assert!(read[0].arc_routing.as_ref().is_some_and(Result::is_ok));
        assert!(read[0].arc_archive.as_ref().is_some_and(Result::is_ok));
        let app = coordinator(|_| {});
        apply(&app, plan, read);
        let state = app.store().snapshot();
        assert!(
            state
                .air_traffic
                .rules
                .iter()
                .any(|r| r.id.as_str().starts_with("arc-R-"))
        );
        assert!(
            state
                .profile_order
                .iter()
                .filter_map(|id| state.profile(id.as_str()))
                .any(|p| p.theme.is_some()),
            "an Arc space's theme becomes its profile's theme"
        );
        assert!(!state.closed.cleaned_tabs.is_empty());
        let progress = app.import_progress().unwrap();
        assert!(progress.stage("linkRules").is_some_and(|s| s.done > 0));
        assert!(progress.stage("archive").is_some_and(|s| s.done > 0));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn zen_container_spaces_get_their_own_data_profile() {
        let root = fixture("home/Library/Application Support/zen");
        let zen = crate::import::definition("zen").unwrap();
        let boxes = crate::import::firefox_profiles(zen, &root)
            .into_iter()
            .find(|p| p.id.contains("Containers"))
            .unwrap();
        let plan = ImportPlan {
            source_id: "zen".into(),
            source_name: "Zen".into(),
            profiles: vec![boxes],
            kinds: vec![
                "tabs".into(),
                "spaces".into(),
                "pinnedTabs".into(),
                "favorites".into(),
            ],
            ..Default::default()
        };
        let read = read_plan(&plan, None, &AtomicBool::new(false)).unwrap();
        let app = coordinator(|_| {});
        apply(&app, plan, read);
        let state = app.store().snapshot();
        assert_eq!(state.profile_order.len(), 4);
        let sharing = state
            .profile_order
            .iter()
            .filter_map(|id| state.profile(id.as_str()))
            .filter(|p| p.data_id.is_some())
            .count();
        assert_eq!(
            sharing, 1,
            "only Side shares Home's data; the container spaces keep their own"
        );
    }

    #[test]
    fn favicons_are_stored_for_the_pages_that_came_over() {
        use std::sync::atomic::AtomicUsize;
        let stored = Arc::new(AtomicUsize::new(0));
        let seen = Arc::clone(&stored);
        let app = coordinator(move |engine| {
            engine.set_service_handler("ac_favicons_set", move |_, _| {
                seen.fetch_add(1, Ordering::SeqCst);
                Ok(json!({ "stored": true }))
            });
        });
        let read = vec![ReadProfile {
            tabs: Some(Ok(vec![ImportedTab {
                url: "https://a.example/".into(),
                ..ImportedTab::default()
            }])),
            favicons: vec![
                ImportedFavicon {
                    page: "https://a.example/".into(),
                    icon: "https://a.example/favicon.ico".into(),
                    png: "iVBORw0KGgo=".into(),
                },
                ImportedFavicon {
                    page: "https://other.example/".into(),
                    icon: "https://other.example/favicon.ico".into(),
                    png: "iVBORw0KGgo=".into(),
                },
            ],
            ..ReadProfile::default()
        }];
        apply(&app, chrome_plan(&["tabs"]), read);
        for _ in 0..50 {
            app.pump();
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert_eq!(stored.load(Ordering::SeqCst), 1);
    }

    fn counted(consent: Option<&ardia_telemetry::Consent>, field: &str) -> u64 {
        ardia_telemetry::counts::take(consent)
            .get(field)
            .and_then(Value::as_u64)
            .unwrap_or(0)
    }

    #[test]
    fn an_import_started_while_sharing_was_off_is_not_counted_once_sharing_is_on() {
        let started = crate::telemetry::test_client::start(false);
        let began = ardia_telemetry::consent_now();
        assert!(began.is_none());
        started
            .client
            .set_sharing(true, ardia_telemetry::SharingSource::Settings, None);
        let now = ardia_telemetry::consent_now();
        ardia_telemetry::counts::take(now.as_ref());
        let app = coordinator(|engine| {
            engine.set_service_handler("ac_history_import", |_, _| {
                Err(ardia_engine::EngineError::Failed("disk full".into()))
            });
        });
        apply_under(&app, chrome_plan(&["history"]), history_read(3), began);
        let taken = ardia_telemetry::counts::take(now.as_ref());
        for field in [
            "import_runs",
            "import_kinds_failed",
            "import_history_batches",
            "import_history_batches_failed",
        ] {
            assert!(
                taken.get(field).is_none(),
                "{field} counted under the later period"
            );
        }
        apply_under(
            &app,
            chrome_plan(&["history"]),
            history_read(3),
            now.clone(),
        );
        assert_eq!(counted(now.as_ref(), "import_runs"), 1);
    }

    #[test]
    fn only_the_site_icons_the_engine_saved_are_counted() {
        let _started = crate::telemetry::test_client::start(true);
        let app = coordinator(|engine| {
            engine.set_service_handler("ac_favicons_set", |_, args| {
                if args["page"] == "https://a.example/" {
                    Ok(json!({ "stored": true }))
                } else if args["page"] == "https://c.example/" {
                    Ok(json!({ "stored": false }))
                } else {
                    Err(ardia_engine::EngineError::Failed("disk full".into()))
                }
            });
        });
        let tab = |url: &str| ImportedTab {
            url: url.into(),
            ..ImportedTab::default()
        };
        let icon = |page: &str| ImportedFavicon {
            page: page.into(),
            icon: format!("{page}favicon.ico"),
            png: "iVBORw0KGgo=".into(),
        };
        let read = vec![ReadProfile {
            tabs: Some(Ok(vec![
                tab("https://a.example/"),
                tab("https://b.example/"),
                tab("https://c.example/"),
            ])),
            favicons: vec![
                icon("https://a.example/"),
                icon("https://b.example/"),
                icon("https://c.example/"),
            ],
            ..ReadProfile::default()
        }];
        let now = ardia_telemetry::consent_now();
        ardia_telemetry::counts::take(now.as_ref());
        apply_under(&app, chrome_plan(&["tabs"]), read, now.clone());
        for _ in 0..50 {
            app.pump();
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert_eq!(counted(now.as_ref(), "import_favicons_stored"), 1);
    }

    #[test]
    fn notes_reach_the_done_step() {
        let app = coordinator(|_| {});
        let read = vec![ReadProfile {
            notes: vec!["left behind".into(), "left behind".into()],
            ..ReadProfile::default()
        }];
        apply(&app, chrome_plan(&["bookmarks"]), read);
        assert_eq!(
            app.import_progress().unwrap().notes,
            vec!["left behind".to_owned()]
        );
    }

    const EVERY_CHROMIUM_FILE_KIND: [&str; 7] = [
        "bookmarks",
        "history",
        "tabs",
        "passwords",
        "cookies",
        "autofill",
        "extensions",
    ];

    fn chrome_fixture_key() -> crate::import_readers::chromium_secrets::Key {
        let secrets: Value =
            serde_json::from_slice(&std::fs::read(fixture("secrets.json")).unwrap()).unwrap();
        crate::import_readers::chromium_secrets::derive_key(
            secrets["chromiumSafeStorageSecret"]
                .as_str()
                .unwrap()
                .as_bytes(),
        )
    }

    fn chrome_user_data(root: &Path, full: bool, bare: usize) -> Vec<ImportBrowserProfile> {
        let source = fixture("home/Library/Application Support/Google/Chrome/Default");
        if full {
            crate::import_readers::copy_tree(&source, &root.join("Default"));
        }
        for n in 1..=bare {
            let dir = root.join(format!("Profile {n}"));
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::copy(source.join("Preferences"), dir.join("Preferences")).unwrap();
        }
        let chrome = crate::import::definition("chrome").unwrap();
        crate::import::chromium_profiles(chrome, root)
    }

    fn chrome_plan_for(profiles: Vec<ImportBrowserProfile>, kinds: &[&str]) -> ImportPlan {
        ImportPlan {
            source_id: "chrome".into(),
            source_name: "Chrome".into(),
            profiles,
            kinds: kinds.iter().map(|k| (*k).to_owned()).collect(),
            ..Default::default()
        }
    }

    fn read_chrome(plan: &ImportPlan) -> Vec<ReadProfile> {
        read_plan_with(
            plan,
            None,
            &AtomicBool::new(false),
            Some(chrome_fixture_key()),
        )
        .unwrap()
    }

    fn kinds_read(read: &ReadProfile) -> Vec<(&'static str, Option<bool>)> {
        vec![
            ("bookmarks", read.bookmarks.as_ref().map(Result::is_ok)),
            ("history", read.history.as_ref().map(Result::is_ok)),
            ("tabs", read.tabs.as_ref().map(Result::is_ok)),
            ("passwords", read.passwords.as_ref().map(Result::is_ok)),
            ("cookies", read.cookies.as_ref().map(Result::is_ok)),
            ("autofill", read.autofill.as_ref().map(Result::is_ok)),
        ]
    }

    fn stage_states(app: &AppCoordinator) -> Vec<(String, StageState)> {
        app.import_progress()
            .unwrap()
            .stages
            .iter()
            .map(|stage| (stage.key.clone(), stage.state.clone()))
            .collect()
    }

    fn history_lands() -> Arc<AppCoordinator> {
        coordinator(|engine| {
            engine.set_service_handler("ac_history_import", |_, _| Ok(json!({ "ok": true })));
        })
    }

    #[test]
    fn profiles_without_a_kinds_files_are_skipped_while_the_full_profile_reads_everything() {
        let root = tempfile::tempdir().unwrap();
        let profiles = chrome_user_data(root.path(), true, 2);
        assert_eq!(profiles.len(), 3);
        let plan = chrome_plan_for(profiles, &EVERY_CHROMIUM_FILE_KIND);
        let read = read_chrome(&plan);
        assert_eq!(read.len(), 3);
        let full = read.iter().find(|r| r.name == "Default").unwrap();
        for (kind, found) in kinds_read(full) {
            assert_eq!(found, Some(true), "the full profile reads {kind}");
        }
        for bare in read.iter().filter(|r| r.name != "Default") {
            for (kind, found) in kinds_read(bare) {
                assert_eq!(found, None, "{} has no {kind} to read", bare.name);
            }
            assert!(bare.extensions.is_some());
        }
    }

    #[test]
    fn a_selected_profile_without_bookmarks_or_history_leaves_those_stages_done() {
        let root = tempfile::tempdir().unwrap();
        let plan = chrome_plan_for(
            chrome_user_data(root.path(), true, 1),
            &["bookmarks", "history", "tabs", "extensions"],
        );
        let read = read_chrome(&plan);
        let app = history_lands();
        apply(&app, plan, read);
        for (kind, state) in stage_states(&app) {
            assert_eq!(state, StageState::Done, "{kind} isn't failed");
        }
        let progress = app.import_progress().unwrap();
        assert!(progress.stage("bookmarks").unwrap().done > 0);
        assert!(progress.stage("history").unwrap().done > 0);
        assert!(progress.stage("tabs").unwrap().done > 0);
    }

    #[test]
    fn every_selected_profile_without_a_kind_imports_nothing_and_fails_nothing() {
        let root = tempfile::tempdir().unwrap();
        let plan = chrome_plan_for(
            chrome_user_data(root.path(), false, 2),
            &EVERY_CHROMIUM_FILE_KIND,
        );
        let read = read_chrome(&plan);
        assert_eq!(read.len(), 2);
        for profile in &read {
            for (kind, found) in kinds_read(profile) {
                assert_eq!(found, None, "{} has no {kind} to read", profile.name);
            }
        }
        let app = coordinator(|_| {});
        apply(&app, plan, read);
        for (kind, state) in stage_states(&app) {
            assert_eq!(state, StageState::Done, "{kind} isn't failed");
        }
        let progress = app.import_progress().unwrap();
        assert!(
            progress
                .stages
                .iter()
                .filter(|stage| stage.key != "extensions")
                .all(|stage| stage.done == 0)
        );
    }

    #[test]
    fn a_profile_with_corrupt_files_still_fails_beside_one_without_them() {
        let root = tempfile::tempdir().unwrap();
        chrome_user_data(root.path(), true, 2);
        let broken = root.path().join("Profile 2");
        std::fs::write(broken.join("Bookmarks"), b"{not json").unwrap();
        std::fs::write(broken.join("History"), b"not a database").unwrap();
        std::fs::write(broken.join("Login Data"), b"not a database").unwrap();
        std::fs::write(broken.join("Cookies"), b"not a database").unwrap();
        std::fs::write(broken.join("Web Data"), b"not a database").unwrap();
        let chrome = crate::import::definition("chrome").unwrap();
        let mut profiles = crate::import::chromium_profiles(chrome, root.path());
        profiles.retain(|p| p.id != "Default");
        let plan = chrome_plan_for(profiles, &EVERY_CHROMIUM_FILE_KIND);
        let read = read_chrome(&plan);
        let broken_name = plan
            .profiles
            .iter()
            .find(|p| p.id == "Profile 2")
            .map(|p| p.name.clone())
            .unwrap();
        let bare = read.iter().find(|r| r.name != broken_name).unwrap();
        for (kind, found) in kinds_read(bare) {
            assert_eq!(found, None, "the bare profile has no {kind} to read");
        }
        let corrupt = read.iter().find(|r| r.name == broken_name).unwrap();
        for (kind, found) in kinds_read(corrupt) {
            if kind != "tabs" {
                assert_eq!(found, Some(false), "a corrupt {kind} file still fails");
            }
        }
        let app = history_lands();
        apply(&app, plan, read);
        let failed: Vec<String> = stage_states(&app)
            .into_iter()
            .filter(|(_, state)| matches!(state, StageState::Failed(_)))
            .map(|(kind, _)| kind)
            .collect();
        assert_eq!(
            failed,
            ["bookmarks", "history", "passwords", "cookies", "autofill"]
        );
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn safari_without_a_bookmarks_file_skips_bookmarks_and_a_corrupt_one_fails() {
        let home = tempfile::tempdir().unwrap();
        let safari = home.path().join("Library/Safari");
        std::fs::create_dir_all(&safari).unwrap();
        std::fs::copy(
            fixture("home/Library/Safari/History.db"),
            safari.join("History.db"),
        )
        .unwrap();
        let plan = ImportPlan {
            source_id: SAFARI.into(),
            source_name: "Safari".into(),
            kinds: vec!["bookmarks".into(), "history".into()],
            ..ImportPlan::default()
        };
        let read = read_plan(&plan, Some(home.path()), &AtomicBool::new(false)).unwrap();
        assert!(read[0].bookmarks.is_none());
        assert!(read[0].history.as_ref().is_some_and(Result::is_ok));
        std::fs::write(safari.join("Bookmarks.plist"), b"not a plist").unwrap();
        let read = read_plan(&plan, Some(home.path()), &AtomicBool::new(false)).unwrap();
        assert!(read[0].bookmarks.as_ref().is_some_and(Result::is_err));
    }

    #[test]
    fn a_selected_profile_whose_folder_is_gone_still_fails() {
        let root = tempfile::tempdir().unwrap();
        let mut profiles = chrome_user_data(root.path(), true, 0);
        profiles.push(ImportBrowserProfile {
            id: "Profile 9".into(),
            name: "Unmounted".into(),
            path: root.path().join("Profile 9").display().to_string(),
            ..ImportBrowserProfile::default()
        });
        let plan = chrome_plan_for(profiles, &["bookmarks", "history"]);
        let read = read_chrome(&plan);
        let gone = read.iter().find(|r| r.name == "Unmounted").unwrap();
        assert!(gone.bookmarks.as_ref().is_some_and(Result::is_err));
        assert!(gone.history.as_ref().is_some_and(Result::is_err));
        let app = history_lands();
        apply(&app, plan, read);
        let progress = app.import_progress().unwrap();
        for kind in ["bookmarks", "history"] {
            let stage = progress.stage(kind).unwrap();
            assert!(matches!(stage.state, StageState::Failed(_)), "{kind} fails");
            assert!(stage.done > 0, "the other profile's {kind} still land");
        }
    }

    #[cfg(unix)]
    fn locked(dir: &Path) -> bool {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o000)).unwrap();
        let shut = std::fs::read_dir(dir).is_err();
        if !shut {
            eprintln!(
                "skipped: {} stays readable with no permissions (running as root?)",
                dir.display()
            );
        }
        shut
    }

    #[cfg(unix)]
    fn unlock(dir: &Path) {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o755)).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn only_a_confirmed_missing_file_counts_as_absent() {
        let root = tempfile::tempdir().unwrap();
        let shut = root.path().join("shut");
        std::fs::create_dir_all(&shut).unwrap();
        std::fs::write(shut.join("Bookmarks"), b"{}").unwrap();
        assert!(crate::import_readers::confirmed_absent(
            &root.path().join("missing")
        ));
        assert!(!crate::import_readers::confirmed_absent(
            &shut.join("Bookmarks")
        ));
        if !locked(&shut) {
            unlock(&shut);
            return;
        }
        let unreadable = !crate::import_readers::confirmed_absent(&shut.join("Bookmarks"));
        unlock(&shut);
        assert!(unreadable);
    }

    #[cfg(unix)]
    #[test]
    fn arc_rules_that_cant_be_inspected_fail_instead_of_being_skipped() {
        use crate::import_readers::arc_extras::ROUTING_FILE;
        let root = tempfile::tempdir().unwrap();
        let arc = root.path().join("Arc");
        std::fs::create_dir_all(&arc).unwrap();
        std::fs::copy(
            fixture("home/Library/Application Support/Arc").join(ROUTING_FILE),
            arc.join(ROUTING_FILE),
        )
        .unwrap();
        let mut plan = arc_plan(&[]);
        plan.profiles[0].path = arc.join("User Data/Default").display().to_string();
        plan.kinds = vec!["linkRules".into()];
        let mut found = ReadProfile::default();
        read_arc_extras(&plan, None, None, &mut found);
        assert!(found.arc_routing.as_ref().is_some_and(Result::is_ok));
        if !locked(&arc) {
            unlock(&arc);
            return;
        }
        let mut locked_out = ReadProfile::default();
        read_arc_extras(&plan, None, None, &mut locked_out);
        unlock(&arc);
        assert!(locked_out.arc_routing.as_ref().is_some_and(Result::is_err));
        std::fs::remove_file(arc.join(ROUTING_FILE)).unwrap();
        let mut gone = ReadProfile::default();
        read_arc_extras(&plan, None, None, &mut gone);
        assert!(gone.arc_routing.is_none());
    }

    #[cfg(unix)]
    #[test]
    fn an_unreadable_sessions_folder_fails_tabs_instead_of_skipping_them() {
        let root = tempfile::tempdir().unwrap();
        chrome_user_data(root.path(), true, 0);
        let sessions = root.path().join("Default/Sessions");
        if !locked(&sessions) {
            unlock(&sessions);
            return;
        }
        let chrome = crate::import::definition("chrome").unwrap();
        let profiles = crate::import::chromium_profiles(chrome, root.path());
        let listed = profiles[0].kinds.contains(&"tabs".to_owned());
        let read = read_chrome(&chrome_plan_for(profiles, &["tabs"]));
        unlock(&sessions);
        assert!(listed);
        let problem = read[0].tabs.as_ref().unwrap().as_ref().unwrap_err();
        assert!(problem.contains("Sessions"), "{problem}");
    }

    #[cfg(unix)]
    #[test]
    fn web_data_that_cant_be_inspected_fails_autofill_instead_of_reading_empty() {
        let root = tempfile::tempdir().unwrap();
        let profile = root.path().join("Default");
        std::fs::create_dir_all(&profile).unwrap();
        std::fs::write(profile.join("Web Data"), b"").unwrap();
        if !locked(&profile) {
            unlock(&profile);
            return;
        }
        let has = crate::import::chromium_has(&profile, "autofill");
        let loaded =
            crate::import_readers::chromium_autofill::load(&profile, None, &AtomicBool::new(false));
        unlock(&profile);
        assert!(has);
        let problem = loaded.err().unwrap();
        assert_ne!(
            problem,
            crate::import_readers::chromium_autofill::NO_AUTOFILL
        );
    }

    #[cfg(unix)]
    #[test]
    fn an_unreadable_firefox_session_store_fails_tabs_instead_of_skipping_them() {
        let profile = tempfile::tempdir().unwrap();
        let backups = profile.path().join("sessionstore-backups");
        std::fs::create_dir_all(&backups).unwrap();
        std::fs::write(backups.join("recovery.jsonlz4"), b"").unwrap();
        if !locked(&backups) {
            unlock(&backups);
            return;
        }
        let has = crate::import::firefox_has(profile.path(), "tabs");
        let loaded = crate::import_readers::firefox::load_session(profile.path());
        unlock(&backups);
        assert!(has);
        let problem = loaded.err().unwrap();
        assert!(problem.contains("sessionstore-backups"), "{problem}");
    }

    #[test]
    fn a_file_that_appeared_after_the_picker_listed_the_profile_is_still_read() {
        let root = tempfile::tempdir().unwrap();
        let profiles = chrome_user_data(root.path(), false, 1);
        assert_eq!(profiles[0].kinds, vec!["extensions".to_owned()]);
        let source = fixture("home/Library/Application Support/Google/Chrome/Default");
        let work = root.path().join("Profile 1");
        for file in ["Bookmarks", "History"] {
            std::fs::copy(source.join(file), work.join(file)).unwrap();
        }
        let read = read_chrome(&chrome_plan_for(profiles, &["bookmarks", "history"]));
        assert!(read[0].bookmarks.as_ref().is_some_and(Result::is_ok));
        assert!(read[0].history.as_ref().is_some_and(Result::is_ok));
    }

    #[test]
    fn a_zen_session_replaced_mid_read_is_no_session_but_a_corrupt_one_fails() {
        let profile = tempfile::tempdir().unwrap();
        let problem = || "zen-sessions.jsonlz4: No such file or directory".to_owned();
        assert_eq!(zen_session_failure(profile.path(), problem()), None);
        std::fs::write(profile.path().join("zen-sessions.jsonlz4"), b"corrupt").unwrap();
        assert_eq!(
            zen_session_failure(profile.path(), problem()),
            Some(Err(problem()))
        );
        let gone = profile.path().join("gone");
        assert_eq!(zen_session_failure(&gone, problem()), Some(Err(problem())));
        assert_eq!(
            zen_session_failure(
                profile.path(),
                crate::import_readers::zen::NO_SESSION.to_owned()
            ),
            None
        );
    }

    #[test]
    fn a_corrupt_zen_session_fails_tabs_when_firefox_has_none() {
        let profile = tempfile::tempdir().unwrap();
        std::fs::write(
            profile.path().join("zen-sessions.jsonlz4"),
            b"not a session",
        )
        .unwrap();
        let plan = ImportPlan {
            source_id: "zen".into(),
            source_name: "Zen".into(),
            profiles: vec![ImportBrowserProfile {
                id: "zen1234.Default".into(),
                name: "Default".into(),
                path: profile.path().display().to_string(),
                ..ImportBrowserProfile::default()
            }],
            kinds: vec!["tabs".into(), "spaces".into(), "pinnedTabs".into()],
            ..Default::default()
        };
        let read = read_plan(&plan, None, &AtomicBool::new(false)).unwrap();
        assert!(read[0].tabs.as_ref().is_some_and(Result::is_err));
        std::fs::remove_file(profile.path().join("zen-sessions.jsonlz4")).unwrap();
        let read = read_plan(&plan, None, &AtomicBool::new(false)).unwrap();
        assert!(read[0].tabs.is_none());
    }

    #[test]
    fn a_file_gone_between_the_check_and_the_read_skips_the_kind() {
        let present = std::cell::Cell::new(true);
        let gone = if_present(
            || present.get(),
            || {
                present.set(false);
                Err::<(), _>("Bookmarks not found".to_owned())
            },
        );
        assert!(gone.is_none());
        let broken = if_present(|| true, || Err::<(), _>("Bookmarks is corrupt".to_owned()));
        assert_eq!(broken, Some(Err("Bookmarks is corrupt".to_owned())));
        assert_eq!(if_present(|| false, || Ok::<_, String>(1)), None);
        assert_eq!(if_present(|| true, || Ok::<_, String>(1)), Some(Ok(1)));
    }

    #[test]
    fn a_firefox_profile_without_places_cookies_or_a_session_is_skipped_for_them() {
        let root = fixture("home/Library/Application Support/Firefox");
        let firefox = crate::import::definition("firefox").unwrap();
        let profiles = crate::import::firefox_profiles(firefox, &root);
        assert_eq!(profiles.len(), 2);
        let plan = ImportPlan {
            source_id: "firefox".into(),
            source_name: "Firefox".into(),
            profiles,
            kinds: ["bookmarks", "history", "tabs", "passwords", "cookies"]
                .iter()
                .map(|k| (*k).to_owned())
                .collect(),
            ..Default::default()
        };
        let read = read_plan(&plan, None, &AtomicBool::new(false)).unwrap();
        let named = |default: bool| {
            let name = &plan
                .profiles
                .iter()
                .find(|p| p.is_default == default)
                .unwrap()
                .name;
            read.iter().find(|r| &r.name == name).unwrap()
        };
        let work = named(false);
        for (kind, found) in kinds_read(work) {
            match kind {
                "passwords" => assert!(found.is_some(), "the work profile reads passwords"),
                _ => assert_eq!(found, None, "the work profile has no {kind} to read"),
            }
        }
        for (kind, found) in kinds_read(named(true)) {
            if kind != "autofill" {
                assert_eq!(found, Some(true), "the default profile reads {kind}");
            }
        }
    }
}
