use super::*;

pub(in crate::import_run) fn zen_session_failure(
    dir: &Path,
    problem: String,
) -> Option<Result<Vec<ImportedTab>, String>> {
    let gone = problem == crate::import_readers::zen::NO_SESSION
        || (dir.is_dir() && crate::import_readers::zen::session_files(dir).is_empty());
    (!gone).then_some(Err(problem))
}

pub(super) fn read_firefox(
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
