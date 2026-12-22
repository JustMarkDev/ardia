use super::*;
use chromium::{read_autofill, read_chromium, read_secrets};

pub(crate) mod chromium;
pub(super) mod firefox;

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

pub(crate) fn sidebar_kinds(plan: &ImportPlan, asks: bool) -> Vec<&'static str> {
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

fn only_in_sidebar(plan: &ImportPlan, profile: &ImportBrowserProfile) -> bool {
    family(plan) == Family::Arc && crate::import::only_in_sidebar(profile)
}

fn by_spaces(plan: &ImportPlan) -> bool {
    definition(&plan.source_id)
        .is_some_and(|d| d.sidebar != ardia_ui::host_data::ImportSidebar::None)
        && ["tabs", "pinnedTabs", "spaces"]
            .iter()
            .any(|k| wants(plan, k))
}

pub(super) fn if_present<T>(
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
    read_plan_reading(
        plan,
        home,
        cancel,
        unlocked,
        asks,
        &platform::dia_tabs_from_dia,
    )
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

pub(super) fn arc_folder_of_plan(plan: &ImportPlan, home: Option<&Path>) -> Option<PathBuf> {
    let from_profile = plan.profiles.iter().find_map(|profile| {
        let user_data = crate::import::user_data_of_profile(Path::new(&profile.path), &profile.id)?;
        crate::import::arc_folder_of(user_data).map(Path::to_path_buf)
    });
    from_profile.or_else(|| crate::import::arc_folder(&crate::import::Places::current(home?)))
}

pub(super) fn read_arc_extras(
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
    let mut found = if only_in_sidebar(plan, profile) {
        Vec::new()
    } else {
        favicons::chromium(&[Path::new(&profile.path)], &pages)
    };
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
        return platform::read_safari(plan, home).map(|read| vec![read]);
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
        None if chromium_based && needs_unlock(plan) => Some(unlock::unlock_key(plan)),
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
            out.push(firefox::read_firefox(plan, profile, cancel));
            continue;
        }
        let tabs_key = key.as_ref().and_then(|k| k.as_ref().ok());
        let sidebar_only = only_in_sidebar(plan, profile);
        let mut read = if sidebar_only {
            ReadProfile {
                name: profile.name.clone(),
                ..ReadProfile::default()
            }
        } else {
            read_chromium(plan, profile, cancel, tabs_key, asks)
        };
        if cancel.load(Ordering::Acquire) {
            break;
        }
        read.color = None;
        if let Some(key) = &key
            && !sidebar_only
        {
            read_secrets(plan, profile, key, cancel, &mut read);
        }
        if wants(plan, "autofill") && !sidebar_only && !cancel.load(Ordering::Acquire) {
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
                .ok_or_else(|| ARC_SIDEBAR_UNREAD.to_owned());
            if all.is_err() {
                read.notes.push(ARC_SIDEBAR_UNREAD.to_owned());
            }
            read.spaces = Some(all.map(|all| spaces_wanted(plan, all)));
        }
        if family(plan) == Family::Arc && wants(plan, "favorites") {
            read.favorites = Some(
                arc.as_ref()
                    .map(|sidebar| {
                        sidebar
                            .favorites
                            .get(&profile.id)
                            .cloned()
                            .unwrap_or_default()
                    })
                    .ok_or_else(|| ARC_SIDEBAR_UNREAD.to_owned()),
            );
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
        if !sidebar_only {
            read.search_engine =
                crate::import_readers::chromium_search_engine::read(Path::new(&profile.path));
        }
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
