use super::*;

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

pub(super) fn favicons_later(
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

impl AppCoordinator {
    pub(super) fn apply_profile(
        &self,
        plan: &ImportPlan,
        cancel: &Arc<AtomicBool>,
        destination: ProfileId,
        profile: ReadProfile,
        favicons: &[ImportedFavicon],
        batch: &mut ImportBatch,
    ) {
        let ImportBatch {
            tallies,
            groups,
            later,
            addresses_landed,
        } = batch;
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
        favicons_later(later, &destination, favicons, data_urls);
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
                        std::rc::Rc::clone(addresses_landed),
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
                Ok(tabs) if family(plan) == Family::Chromium && !profile.dia.source => {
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
}
