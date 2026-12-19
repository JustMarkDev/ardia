use crate::import_readers::dia_tabs::DiaTabsResult;
use crate::import_readers::{ImportedTab, SpaceSuggestion};
use crate::import_run::{
    DIA_NOT_BROUGHT, ReadProfile, SAFARI, SAFARI_EXPORT, SIDEBAR_UNREAD, read, wants,
};
use ardia_ui::host_data::{ImportBrowserProfile, ImportPlan};
use std::path::Path;

pub fn dia_tabs_from_dia() -> Option<Result<DiaTabsResult, String>> {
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

pub fn read_dia_sidebar(
    plan: &ImportPlan,
    profile: &ImportBrowserProfile,
    tabs_key: Option<&crate::import_readers::chromium_sessions::SessionKey>,
    asks: bool,
    app_kinds: &[&str],
    read: &mut ReadProfile,
) {
    let sidebar = tabs_key
        .ok_or_else(|| "Unlock Dia to read its sidebar".to_owned())
        .and_then(|key| {
            crate::import_readers::dia_sidebar::load(
                Path::new(&profile.path),
                &profile.id,
                key.root_bytes(),
            )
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
            if read::sidebar_kinds(plan, asks)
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

pub fn read_safari(plan: &ImportPlan, home: Option<&Path>) -> Result<ReadProfile, String> {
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

#[cfg(test)]
#[path = "../tests/macos.rs"]
mod tests;
