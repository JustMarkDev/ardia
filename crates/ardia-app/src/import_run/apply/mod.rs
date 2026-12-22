use super::search_engine::EngineAdoption;
use super::*;

mod finish;
mod profile;
use profile::favicons_later;

type Work = Box<dyn FnOnce(&AppCoordinator) -> Result<Pending, String>>;

struct Later {
    kind: Option<&'static str>,
    profile: ProfileId,
    bookmarks: bool,
    work: Work,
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
struct ImportBatch {
    tallies: std::collections::HashMap<&'static str, Tally>,
    groups: Vec<ExtensionGroup>,
    later: Vec<Later>,
    addresses_landed: std::rc::Rc<std::cell::Cell<usize>>,
}

impl AppCoordinator {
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

    fn take_lost_tabs(&self, plan: &ImportPlan) -> Vec<(&'static str, usize)> {
        let (tabs, favorites) = {
            let mut bridge = self.bridge.lock();
            (
                std::mem::take(&mut bridge.import_tabs_lost),
                std::mem::take(&mut bridge.import_favorites_lost),
            )
        };
        let picked_tabs = ["tabs", "pinnedTabs"].iter().any(|k| wants(plan, k));
        let favorites_step = if wants(plan, "favorites") || !picked_tabs {
            "favorites"
        } else {
            "tabs"
        };
        [("tabs", tabs), (favorites_step, favorites)]
            .into_iter()
            .filter(|(_, count)| *count > 0)
            .collect()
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
        let _ = self.take_lost_tabs(&plan);
        let mut batch = ImportBatch::default();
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
                batch
                    .tallies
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
                let tally = batch.tallies.entry("tabs").or_default();
                match spaces {
                    Ok(spaces) => {
                        let favorites = match profile.favorites.take() {
                            Some(Ok(tabs)) => tabs,
                            Some(Err(problem)) => {
                                batch
                                    .tallies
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
                        let tally = batch.tallies.entry("tabs").or_default();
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
                                &mut batch.later,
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
                    batch
                        .tallies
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
                            &mut batch.later,
                            head,
                            &favicons,
                            tabs.iter().map(|t| t.url.clone()).collect(),
                        );
                        essentials += self.import_favorites(head, &tabs);
                    }
                }
                batch.tallies.entry("favorites").or_default().done += essentials;
                batch.tallies.entry("tabs").or_default().done += essentials;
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
                        &mut batch.later,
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
                batch.tallies.entry("tabs").or_default().done += tabs;
                if wants(&plan, "pinnedTabs") {
                    batch.tallies.entry("pinnedTabs").or_default();
                }
                if wants(&plan, "favorites") {
                    batch.tallies.entry("favorites").or_default();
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
            self.apply_profile(&plan, cancel, destination, profile, &favicons, &mut batch);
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
            let tally = batch.tallies.entry("linkRules").or_default();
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
            let tally = batch.tallies.entry("archive").or_default();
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
        let lost = self.take_lost_tabs(&plan);
        for &(step, count) in &lost {
            let problem = format!("{} couldn't be added.", plural(count, "tab"));
            batch
                .tallies
                .entry(step)
                .or_default()
                .problems
                .push(problem);
        }
        if !lost.is_empty() {
            let count: usize = lost.iter().map(|(_, count)| count).sum();
            notes.push(format!(
                "{} couldn't be added. Import again to add what's missing: tabs you already have are skipped.",
                plural(count, "tab")
            ));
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
        self.complete_import_batch(run, cancel, &plan, batch, adoption, consent);
    }
}
