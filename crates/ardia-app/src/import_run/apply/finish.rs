use super::*;

const PROFILE_WAIT: std::time::Duration = std::time::Duration::from_secs(20);
const PROFILE_POLL: std::time::Duration = std::time::Duration::from_millis(40);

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

impl AppCoordinator {
    fn installed_extension_ids(&self, profile: &ProfileId) -> HashSet<String> {
        self.bridge
            .lock()
            .extension_lists
            .get(profile)
            .map(|items| items.iter().map(|(item, _)| item.id.clone()).collect())
            .unwrap_or_default()
    }

    pub(super) fn complete_import_batch(
        &self,
        run: u64,
        cancel: &Arc<AtomicBool>,
        plan: &ImportPlan,
        batch: ImportBatch,
        adoption: EngineAdoption,
        consent: Option<ardia_telemetry::Consent>,
    ) {
        let ImportBatch {
            mut tallies,
            groups,
            later,
            addresses_landed,
        } = batch;
        for kind in ["spaces", "pinnedTabs"] {
            if !wants(plan, kind) {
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
}
