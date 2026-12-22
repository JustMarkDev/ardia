use std::path::{Path, PathBuf};

use ardia_ui::host_data::{ImportBrowser, ImportBrowserProfile, ImportSidebar};
use serde_json::Value;

use super::{BROWSERS, BrowserDefinition, Family, Places, Platform, SAFARI_KINDS, arc_folder_of};

pub(crate) fn inside_root(root: &Path, relative: &str) -> Option<PathBuf> {
    use std::path::Component;
    if relative == "." {
        return Some(root.to_path_buf());
    }
    let parts = Path::new(relative);
    if relative.is_empty()
        || relative.contains('\0')
        || !parts
            .components()
            .all(|c| matches!(c, Component::Normal(_)))
    {
        return None;
    }
    let joined = root.join(parts);
    let real_root = root.canonicalize().ok()?;
    let real = joined.canonicalize().ok()?;
    (real.starts_with(&real_root) && real != real_root).then_some(joined)
}

fn is_chromium_profile(dir: &Path) -> bool {
    ["Preferences", "Bookmarks", "History", "Login Data"]
        .iter()
        .any(|file| dir.join(file).is_file())
}

pub fn chromium_reads(dir: &Path, kind: &str) -> bool {
    !dir.is_dir() || chromium_has(dir, kind)
}

pub fn firefox_reads(dir: &Path, kind: &str) -> bool {
    !dir.is_dir() || firefox_has(dir, kind)
}

pub fn chromium_has(dir: &Path, kind: &str) -> bool {
    use crate::import_readers::{chromium_sessions, confirmed_absent};
    let has = |names: &[&str]| names.iter().any(|n| !confirmed_absent(&dir.join(n)));
    match kind {
        "bookmarks" => has(&["Bookmarks", "AccountBookmarks"]),
        "history" => has(&["History"]),
        "tabs" => {
            chromium_sessions::latest_file(dir).is_some()
                || chromium_sessions::session_folder_problem(dir).is_some()
        }
        "passwords" => has(&["Login Data", "Login Data For Account"]),
        "cookies" => has(&["Network/Cookies", "Cookies"]),
        "autofill" => has(&["Web Data"]),
        "extensions" => has(&["Extensions", "Preferences", "Secure Preferences"]),
        _ => false,
    }
}

const CHROMIUM_FILE_KINDS: [&str; 7] = [
    "bookmarks",
    "history",
    "tabs",
    "passwords",
    "cookies",
    "autofill",
    "extensions",
];

fn chromium_kinds(dir: &Path, arc: bool) -> Vec<String> {
    CHROMIUM_FILE_KINDS
        .into_iter()
        .filter(|kind| !(arc && *kind == "tabs") && chromium_has(dir, kind))
        .map(str::to_owned)
        .collect()
}

pub fn firefox_has(dir: &Path, kind: &str) -> bool {
    use crate::import_readers::{confirmed_absent, firefox};
    let has = |name: &str| !confirmed_absent(&dir.join(name));
    match kind {
        "bookmarks" | "history" => has("places.sqlite"),
        "tabs" => firefox::session_file(dir).is_some() || firefox::session_problem(dir).is_some(),
        "passwords" => has("logins.json") || has("logins.db"),
        "cookies" => has("cookies.sqlite"),
        _ => false,
    }
}

pub fn chromium_profiles(definition: &BrowserDefinition, root: &Path) -> Vec<ImportBrowserProfile> {
    let local_state = crate::import_readers::read_regular(
        &root.join("Local State"),
        crate::import_readers::PROFILE_FILE_BYTES,
    )
    .ok()
    .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok());
    let profile = local_state.as_ref().and_then(|s| s.get("profile"));
    let empty = serde_json::Map::new();
    let info_cache = profile
        .and_then(|p| p.get("info_cache"))
        .and_then(Value::as_object)
        .unwrap_or(&empty);
    let order: Vec<String> = profile
        .and_then(|p| p.get("profiles_order"))
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::to_owned)
        .collect();
    let last_used = profile
        .and_then(|p| p.get("last_used"))
        .and_then(Value::as_str)
        .map(str::to_owned);
    let mut dirs: Vec<String> = Vec::new();
    if definition.root_is_profile && is_chromium_profile(root) {
        dirs.push(".".into());
    }
    let mut cached: Vec<&String> = info_cache.keys().collect();
    cached.sort();
    for dir in order.iter().chain(cached) {
        if !dirs.contains(dir) {
            dirs.push(dir.clone());
        }
    }
    let mut listed: Vec<String> = std::fs::read_dir(root)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| n == "Default" || n.starts_with("Profile "))
        .collect();
    listed.sort();
    for name in listed {
        if !dirs.contains(&name) {
            dirs.push(name);
        }
    }
    if definition.root_is_profile {
        let mut side: Vec<String> = std::fs::read_dir(root.join("_side_profiles"))
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| format!("_side_profiles/{}", e.file_name().to_string_lossy()))
            .collect();
        side.sort();
        dirs.extend(side);
    }
    let arc = definition.family == Family::Arc;
    let mut out = Vec::new();
    let mut fallback = 0;
    for dir in dirs {
        let Some(path) = inside_root(root, &dir) else {
            continue;
        };
        if !is_chromium_profile(&path) {
            continue;
        }
        fallback += 1;
        let info = info_cache.get(&dir).or_else(|| {
            (dir == ".")
                .then(|| info_cache.get("Default").or_else(|| info_cache.get("")))
                .flatten()
        });
        let text = |key: &str| {
            info.and_then(|i| i.get(key))
                .and_then(Value::as_str)
                .filter(|v| !v.is_empty())
                .map(str::to_owned)
        };
        let name = text("name").unwrap_or_else(|| {
            if dir == "Default" || dir == "." {
                "Default".into()
            } else {
                format!("Profile {fallback}")
            }
        });
        out.push(ImportBrowserProfile {
            name,
            path: path.to_string_lossy().into_owned(),
            email: text("user_name"),
            is_default: dir == last_used.clone().unwrap_or_else(|| "Default".into())
                || (dir == "." && last_used.is_none()),
            kinds: chromium_kinds(&path, arc),
            tabs_need_key: !arc && crate::import_readers::chromium_sessions::needs_key(&path),
            id: dir,
            ..ImportBrowserProfile::default()
        });
    }
    out
}

const ARC_SIDEBAR_KINDS: [&str; 4] = ["spaces", "pinnedTabs", "tabs", "favorites"];

pub fn only_in_sidebar(profile: &ImportBrowserProfile) -> bool {
    !profile.kinds.is_empty()
        && !profile
            .kinds
            .iter()
            .any(|kind| kind != "tabs" && CHROMIUM_FILE_KINDS.contains(&kind.as_str()))
}

fn sidebar_only_profile(user_data: &Path, id: &str) -> ImportBrowserProfile {
    use std::path::Component;
    let mut parts = Path::new(id).components();
    let one_folder = matches!(parts.next(), Some(Component::Normal(_))) && parts.next().is_none();
    let folder = if one_folder { id } else { "Unknown Profile" };
    ImportBrowserProfile {
        id: id.to_owned(),
        name: id.to_owned(),
        path: user_data.join(folder).to_string_lossy().into_owned(),
        ..ImportBrowserProfile::default()
    }
}

fn sidebar_profile_ids(
    sidebar: &crate::import_readers::arc_sidebar::ArcSidebar,
) -> std::collections::BTreeSet<&str> {
    let spaces = sidebar.spaces.iter().map(|s| s.profile_id.as_str());
    spaces
        .chain(sidebar.favorites.keys().map(String::as_str))
        .collect()
}

fn attach_arc_spaces(home: &Path, user_data: &Path, profiles: &mut Vec<ImportBrowserProfile>) {
    use crate::import_readers::arc_sidebar;
    let Some(folder) = arc_folder_of(user_data) else {
        return;
    };
    let sidebar = arc_sidebar::load(folder);
    for id in sidebar.iter().flat_map(sidebar_profile_ids) {
        if !profiles.iter().any(|p| p.id == id) {
            profiles.push(sidebar_only_profile(user_data, id));
        }
    }
    let names: std::collections::HashMap<String, String> = sidebar
        .as_ref()
        .map(|s| {
            s.spaces
                .iter()
                .rev()
                .map(|sp| (sp.id.clone(), sp.name.clone()))
                .collect()
        })
        .unwrap_or_default();
    let mut extras = Vec::new();
    if let Some(routing) = arc_sidebar::bounded_read(
        &folder.join(crate::import_readers::arc_extras::ROUTING_FILE),
        folder,
        crate::import_readers::arc_extras::ROUTING_BYTES,
    )
    .and_then(|data| crate::import_readers::arc_extras::routing(&data, &names).ok())
        && (!routing.rules.is_empty() || routing.skipped > 0 || routing.changes_fallback())
    {
        extras.push("linkRules");
    }
    if folder
        .join(crate::import_readers::arc_extras::ARCHIVE_FILE)
        .exists()
        || crate::import_readers::arc_extras::threshold(
            &crate::import_readers::arc_extras::preferences_file(home),
        )
        .is_some()
    {
        extras.push("archive");
    }
    for profile in profiles.iter_mut() {
        for kind in &extras {
            add_kind(&mut profile.kinds, kind);
        }
    }
    let Some(sidebar) = sidebar else {
        if !crate::import_readers::confirmed_absent(&folder.join(arc_sidebar::SIDEBAR_FILE)) {
            for profile in profiles {
                for kind in ARC_SIDEBAR_KINDS {
                    add_kind(&mut profile.kinds, kind);
                }
            }
        }
        return;
    };
    for profile in profiles {
        let spaces: Vec<&crate::import_readers::SpaceSuggestion> = sidebar
            .spaces
            .iter()
            .filter(|s| s.profile_id == profile.id)
            .collect();
        profile.spaces = spaces.iter().map(|s| space_summary(s, None)).collect();
        if !spaces.is_empty() {
            for kind in ["spaces", "pinnedTabs", "tabs"] {
                add_kind(&mut profile.kinds, kind);
            }
        }
        if sidebar
            .favorites
            .get(&profile.id)
            .is_some_and(|f| !f.is_empty())
        {
            add_kind(&mut profile.kinds, "favorites");
        }
    }
}

pub fn is_access_denied(dir: &Path) -> bool {
    if std::fs::symlink_metadata(dir).is_err() {
        return false;
    }
    match std::fs::read_dir(dir) {
        Ok(_) => false,
        Err(e) => e.kind() == std::io::ErrorKind::PermissionDenied,
    }
}

fn add_kind(kinds: &mut Vec<String>, kind: &str) {
    if !kinds.iter().any(|k| k == kind) {
        kinds.push(kind.to_owned());
    }
}

fn space_summary(
    space: &crate::import_readers::SpaceSuggestion,
    container_name: Option<String>,
) -> ardia_ui::host_data::ImportSpace {
    ardia_ui::host_data::ImportSpace {
        id: space.id.clone(),
        name: space.name.clone(),
        color: space.color.clone(),
        emoji: space.emoji.clone(),
        pinned_count: space.pinned_count(),
        tab_count: space.tabs.len(),
        container_name,
    }
}

pub fn firefox_profiles(definition: &BrowserDefinition, root: &Path) -> Vec<ImportBrowserProfile> {
    use crate::import_readers::{firefox, zen};
    let Ok(ini) = crate::import_readers::read_regular(
        &root.join("profiles.ini"),
        crate::import_readers::PROFILE_FILE_BYTES,
    ) else {
        return Vec::new();
    };
    firefox::profiles(&String::from_utf8_lossy(&ini))
        .into_iter()
        .filter_map(|p| {
            let dir = inside_root(root, &p.path)?;
            if !dir.is_dir() {
                return None;
            }
            let mut kinds: Vec<String> = ["bookmarks", "history", "tabs", "passwords", "cookies"]
                .into_iter()
                .filter(|kind| firefox_has(&dir, kind))
                .map(str::to_owned)
                .collect();
            let mut spaces = Vec::new();
            if definition.sidebar == ImportSidebar::Zen
                && let Ok(sidebar) = zen::load(&dir, &p.path)
                && !sidebar.spaces.is_empty()
            {
                let containers = zen::container_names(&dir);
                spaces = sidebar
                    .spaces
                    .iter()
                    .map(|s| {
                        space_summary(s, s.container.and_then(|c| containers.get(&c).cloned()))
                    })
                    .collect();
                kinds.extend(["spaces".to_owned(), "pinnedTabs".to_owned()]);
                add_kind(&mut kinds, "tabs");
                if !sidebar.essentials.is_empty() {
                    kinds.push("favorites".into());
                }
            }
            Some(ImportBrowserProfile {
                id: p.path.clone(),
                name: p.name,
                path: dir.to_string_lossy().into_owned(),
                email: None,
                is_default: p.is_default,
                kinds,
                spaces,
                ..ImportBrowserProfile::default()
            })
        })
        .collect()
}

pub fn detect_browsers(places: &Places) -> Vec<ImportBrowser> {
    detect_browsers_at(places, &|bundles: &[&str]| {
        bundles
            .iter()
            .any(|bundle| crate::app_icons::app_path_for_bundle(bundle).is_some())
    })
}

pub fn detect_browsers_with(
    home: &Path,
    installed: &dyn Fn(&[&str]) -> bool,
) -> Vec<ImportBrowser> {
    detect_browsers_at(&Places::on(Platform::current(), home), installed)
}

pub(super) fn detect_browsers_at(
    places: &Places,
    installed: &dyn Fn(&[&str]) -> bool,
) -> Vec<ImportBrowser> {
    let home = places.home.as_path();
    BROWSERS
        .iter()
        .filter_map(|definition| {
            let mut profiles = match definition.family {
                Family::Safari => {
                    if !(places.platform == Platform::Mac && home.join("Library/Safari").is_dir()) {
                        return None;
                    }
                    Vec::new()
                }
                Family::Firefox => firefox_profiles(definition, &definition.data_dir_in(places)?),
                Family::Chromium | Family::Arc => {
                    let root = definition.data_dir_in(places)?;
                    let mut found = chromium_profiles(definition, &root);
                    if definition.family == Family::Arc {
                        attach_arc_spaces(home, &root, &mut found);
                    }
                    found
                }
            };
            let asks_app_for_tabs = definition.id == "dia" && installed(definition.bundle_ids);
            if asks_app_for_tabs {
                for profile in &mut profiles {
                    profile.kinds.retain(|k| k != "tabs");
                    profile
                        .kinds
                        .extend(["tabs".to_owned(), "pinnedTabs".to_owned()]);
                    profile.tabs_need_key = false;
                }
            }
            if definition.id == "dia" {
                for profile in &mut profiles {
                    if Path::new(&profile.path).join("tabs.db").exists() {
                        profile.dia_sidebar = true;
                        profile.tabs_need_key = true;
                        for kind in ["tabs", "pinnedTabs", "favorites"] {
                            add_kind(&mut profile.kinds, kind);
                        }
                    }
                }
            }
            let needs_full_disk_access = definition.family != Family::Safari
                && profiles.is_empty()
                && definition.data_dir_in(places).is_some_and(|root| {
                    is_access_denied(&root)
                        && ["Local State", "Default", "profiles.ini"]
                            .iter()
                            .any(|name| std::fs::symlink_metadata(root.join(name)).is_ok())
                });
            if definition.family != Family::Safari && profiles.is_empty() && !needs_full_disk_access
            {
                return None;
            }
            let kinds = if definition.family == Family::Safari {
                SAFARI_KINDS.iter().map(|k| (*k).to_owned()).collect()
            } else {
                let mut kinds: Vec<String> = Vec::new();
                for profile in &profiles {
                    for kind in &profile.kinds {
                        add_kind(&mut kinds, kind);
                    }
                }
                kinds
            };
            Some(ImportBrowser {
                id: definition.id.to_owned(),
                name: definition.name.to_owned(),
                profiles,
                kinds,
                sidebar: definition.sidebar,
                needs_keychain: definition.is_chromium_based(),
                keychain_service: definition.keychain.map(|(service, _)| service.to_owned()),
                asks_app_for_tabs,
                needs_full_disk_access,
                safari_access: definition.family == Family::Safari
                    && crate::import_readers::safari_has_access(home),
            })
        })
        .collect()
}
