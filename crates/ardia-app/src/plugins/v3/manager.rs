use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use ardia_shell::{DirectorySource, RuntimeConfig, ShellRuntime, ThemePalette};
use ardia_telemetry::plugins_v3::{self as telemetry, Event, Failure, Timing};
use ardia_ui::shell_widgets::{WidgetPolicy, plugin_widgets};
use parking_lot::{Mutex, RwLock};

use super::discovery::{self, Source};
use super::env::V3Env;
use super::grants::{self, GrantBook};
use super::host::{self, CtxParts, PluginCtx, ThemeInfo};
use super::manifest::ManifestV3;
use super::pillars::{self, Pillars};
use super::ui::{UiOp, UiSink};

pub const LOAD_TIMEOUT: Duration = Duration::from_secs(10);
pub const STOP_TIMEOUT: Duration = Duration::from_secs(2);
pub const SHUTDOWN_BUDGET: Duration = Duration::from_secs(4);
pub const CLOSING: &str = "Ardia is closing";
pub const STALE_REVIEW: &str =
    "It changed while you were reviewing it. Check What it gets on its page, then turn it on.";

#[path = "manager_ops.rs"]
mod ops;
#[path = "manager_park.rs"]
mod park;
#[path = "manager_safe.rs"]
mod safe;

#[path = "manager_catalog.rs"]
mod catalog;
#[path = "manager_delivery.rs"]
mod delivery;
#[path = "manager_entry.rs"]
mod entry;

use entry::{Entry, still_approved};

pub use ops::theme_info;
pub use safe::Inspected;

pub struct ManagerConfig {
    pub data_dir: PathBuf,
    pub config_dir: PathBuf,
    pub isolated: bool,
    pub persist_grants: bool,
}

struct Running {
    ctx: Arc<PluginCtx>,
    runtime: ShellRuntime,
    source: Source,
    dir: PathBuf,
    pillars: Option<Arc<Pillars>>,
}

#[derive(Clone, Default)]
struct PushedPalette {
    palette: Option<ThemePalette>,
    revision: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct IntactCacheEntry {
    digest: String,
    stamp: super::official::TreeStamp,
    intact: bool,
    verified_at: Instant,
}

impl IntactCacheEntry {
    fn is_fresh(&self) -> bool {
        #[cfg(unix)]
        {
            let _ = self.verified_at;
            true
        }
        #[cfg(not(unix))]
        {
            self.verified_at.elapsed() < std::time::Duration::from_secs(30)
        }
    }
}

pub struct Manager {
    config: ManagerConfig,
    env: Arc<dyn V3Env>,
    ui: Arc<dyn UiSink>,
    theme: Arc<RwLock<ThemeInfo>>,
    palette: RwLock<PushedPalette>,
    book: Mutex<GrantBook>,
    plugins: Mutex<BTreeMap<String, Entry>>,
    lifecycle: Mutex<()>,
    stopped: AtomicBool,
    pending_work: AtomicUsize,
    folder_watch: Mutex<Option<Arc<crate::folder_watch::FolderWatcher>>>,
    journal: Arc<super::event_journal::EventJournal>,
    journal_watch: Mutex<Option<super::env::Guard>>,
    profile_gate: Arc<host::storage::ProfileStoreGate>,
    file_image_limiter: Arc<crate::shell::ImageFetchLimiter>,
    image_budgets: Mutex<BTreeMap<String, Arc<super::image_loader::PluginImageBudget>>>,
    cdp_routes: Arc<host::cdp::Routes>,
    pillar_shared: Arc<pillars::Shared>,
    safe_mode: Mutex<Option<super::safe_mode::SafeModeReason>>,
    safe_mode_wish: Mutex<Option<super::safe_mode::SafeModeWish>>,
    reload_times: Mutex<BTreeMap<String, f64>>,
    hot: Mutex<Option<Arc<super::hot_reload::HotReloader>>>,
    programs: Arc<super::programs::Linker>,
    official_installs: Mutex<BTreeMap<String, Arc<AtomicBool>>>,
    official_transport: Mutex<Option<Arc<dyn crate::plugins::official::Download>>>,
    intact_cache: Mutex<BTreeMap<String, IntactCacheEntry>>,
    #[cfg(test)]
    tree_hashes_before: AtomicUsize,
    #[cfg(test)]
    hashes_during_discovery: AtomicUsize,
}

struct WorkGuard(Arc<Manager>);

impl WorkGuard {
    fn enter(manager: &Arc<Manager>) -> Self {
        manager.pending_work.fetch_add(1, Ordering::AcqRel);
        WorkGuard(Arc::clone(manager))
    }
}

impl Drop for WorkGuard {
    fn drop(&mut self) {
        self.0.pending_work.fetch_sub(1, Ordering::AcqRel);
    }
}

impl Manager {
    pub fn new(config: ManagerConfig, env: Arc<dyn V3Env>, ui: Arc<dyn UiSink>) -> Arc<Manager> {
        let book = if config.persist_grants {
            GrantBook::load(&config.data_dir)
        } else {
            GrantBook::in_memory()
        };
        let pillar_shared =
            pillars::Shared::new(&config.data_dir, Arc::clone(&env), config.persist_grants);
        let programs = Arc::new(super::programs::Linker::new(
            &config.data_dir,
            config.isolated,
        ));
        let official_transport = (!config.isolated).then(|| {
            Arc::new(crate::plugins::official::HttpDownload)
                as Arc<dyn crate::plugins::official::Download>
        });
        let journal = Arc::new(super::event_journal::EventJournal::open(
            &config.data_dir,
            config.persist_grants,
        ));
        #[cfg(test)]
        let tree_hashes_before = crate::plugins::official::tree_hashes_beneath(
            &discovery::roots(&config.data_dir, &config.config_dir)[1].0,
        );
        let manager = Arc::new(Manager {
            config,
            env,
            ui,
            theme: Arc::new(RwLock::new(theme_info(&ThemePalette::default(), true, 0))),
            palette: RwLock::new(PushedPalette::default()),
            book: Mutex::new(book),
            plugins: Mutex::new(BTreeMap::new()),
            lifecycle: Mutex::new(()),
            stopped: AtomicBool::new(false),
            pending_work: AtomicUsize::new(0),
            folder_watch: Mutex::new(None),
            journal,
            journal_watch: Mutex::new(None),
            profile_gate: Arc::default(),
            file_image_limiter: crate::shell::ImageFetchLimiter::new(
                super::image_loader::MAX_CONCURRENT_FILE_IMAGE_LOADS,
            ),
            image_budgets: Mutex::new(BTreeMap::new()),
            cdp_routes: Arc::default(),
            pillar_shared,
            safe_mode: Mutex::new(None),
            safe_mode_wish: Mutex::new(None),
            reload_times: Mutex::new(BTreeMap::new()),
            hot: Mutex::new(None),
            programs,
            official_installs: Mutex::new(BTreeMap::new()),
            official_transport: Mutex::new(official_transport),
            intact_cache: Mutex::new(BTreeMap::new()),
            #[cfg(test)]
            tree_hashes_before: AtomicUsize::new(tree_hashes_before),
            #[cfg(test)]
            hashes_during_discovery: AtomicUsize::new(0),
        });
        manager.start_journal_watch();
        manager
    }

    #[cfg(test)]
    pub(super) fn folder_watcher(&self) -> Option<Arc<crate::folder_watch::FolderWatcher>> {
        self.folder_watch.lock().clone()
    }

    #[cfg(test)]
    pub fn settled(&self) -> bool {
        self.pending_work.load(Ordering::Acquire) == 0
    }

    #[cfg(test)]
    pub fn intact_hash_passes(&self) -> usize {
        crate::plugins::official::tree_hashes_beneath(&self.official_root())
            - self.tree_hashes_before.load(Ordering::Acquire)
    }

    #[cfg(test)]
    pub fn intact_hash_passes_during_discovery(&self) -> usize {
        self.hashes_during_discovery.load(Ordering::Acquire)
    }

    #[cfg(test)]
    pub fn reset_intact_hash_passes(&self) {
        self.tree_hashes_before.store(
            crate::plugins::official::tree_hashes_beneath(&self.official_root()),
            Ordering::Release,
        );
    }

    #[cfg(test)]
    pub fn theme_snapshot(&self) -> (ThemeInfo, Option<ThemePalette>, u64) {
        let pushed = self.palette.read();
        (
            self.theme.read().clone(),
            pushed.palette.clone(),
            pushed.revision,
        )
    }

    #[cfg(test)]
    pub fn runtime_palette(&self, id: &str) -> Option<Arc<ardia_shell::ThemePalette>> {
        self.plugins
            .lock()
            .get(id)
            .and_then(|entry| entry.running.as_ref())
            .map(|running| running.runtime.palette())
    }

    pub fn roots(&self) -> [(PathBuf, Source); 2] {
        discovery::roots(&self.config.data_dir, &self.config.config_dir)
    }

    pub fn start(self: &Arc<Self>) {
        let started = Instant::now();
        self.start_journal_watch();
        self.discover();
        self.recover_parked();
        telemetry::took(Timing::Discovery, started.elapsed());
        #[cfg(test)]
        self.hashes_during_discovery
            .store(self.intact_hash_passes(), Ordering::Release);
        let keep: BTreeSet<String> = self
            .ids()
            .into_iter()
            .filter(|id| {
                self.effective(id)
                    .is_some_and(|effective| effective.enabled)
            })
            .collect();
        let launching = if self.refuses_in_safe_mode() {
            BTreeSet::new()
        } else {
            keep.clone()
        };
        self.warm_intact_cache_except(&launching);
        self.pillar_shared.reconcile_orphans(keep);
        self.pillar_shared.set_safe(self.refuses_in_safe_mode());
        self.reconcile_programs_at_start();
        self.migrate_at_start();
        for id in self.ids() {
            if self.refuses_in_safe_mode()
                || !self.effective(&id).is_some_and(|grant| grant.enabled)
            {
                let reason = self
                    .start_problem(&id)
                    .unwrap_or("Turned off in Settings › Plugins.");
                log::info!(target: "ardia_app::plugins::v3", "{id} skipped: {reason}");
            } else if let Err(problem) = self.enable(&id) {
                log::warn!(target: "ardia_app::plugins::v3", "{id} didn't start: {problem}");
            }
        }
        self.watch_folders();
        self.start_hot_reload();
        self.warm_intact_cache();
        self.env.changed();
        self.upgrade_legacy_officials();
    }

    pub fn profiles_changed(&self) {
        self.pillar_shared.profiles_changed();
    }

    #[cfg(test)]
    pub fn flush_journal(&self) {
        self.journal.flush();
    }

    fn drop_profile_stores(&self, profile: &str) {
        self.profile_gate.revoke_with(profile, || {
            let running: Vec<Arc<PluginCtx>> = self
                .plugins
                .lock()
                .values()
                .filter_map(|entry| entry.running.as_ref().map(|r| Arc::clone(&r.ctx)))
                .collect();
            for ctx in running {
                ctx.stores.invalidate_profile_locked(profile);
            }
        });
    }

    pub(super) fn start_journal_watch(self: &Arc<Self>) {
        if self.closing() || self.journal_watch.lock().is_some() {
            return;
        }
        if let Some(state) = self.env.state() {
            self.journal.prime(&state);
        }
        let journal = Arc::clone(&self.journal);
        let data_dir = self.config.data_dir.clone();
        let weak = Arc::downgrade(self);
        let guard = self.env.watch_updates(Box::new(move |update| {
            let deleted_profiles =
                journal.observe_update(&update.state, &update.history_deleted_profiles);
            for profile in deleted_profiles {
                if let Some(manager) = weak.upgrade() {
                    manager.drop_profile_stores(&profile);
                }
                journal.enqueue_wipe_profile(data_dir.clone(), profile);
            }
        }));
        let mut slot = self.journal_watch.lock();
        if self.closing() || slot.is_some() {
            return;
        }
        *slot = guard;
    }

    pub fn discover(&self) {
        let _serial = self.lifecycle.lock();
        self.discover_locked();
    }

    fn discover_locked(&self) {
        let found = self.discovered();
        let listed: BTreeSet<String> = found.iter().map(|found| found.id.clone()).collect();
        let mut fresh = Vec::new();
        let mut stale = Vec::new();
        let mut dropped = Vec::new();
        {
            let book = self.book.lock();
            let mut plugins = self.plugins.lock();
            stale.extend(
                plugins
                    .iter()
                    .filter(|(id, entry)| entry.running.is_some() && !listed.contains(*id))
                    .map(|(id, _)| id.clone()),
            );
            plugins.retain(|id, entry| {
                let kept = entry.running.is_some() || listed.contains(id);
                if !kept {
                    dropped.push(id.clone());
                }
                kept
            });
            for found in found {
                if found
                    .manifest
                    .as_ref()
                    .is_err_and(|problems| !problems.is_empty())
                {
                    telemetry::failed(Failure::Manifest);
                }
                match plugins.get_mut(&found.id) {
                    Some(entry) => {
                        if entry.running.as_ref().is_some_and(|running| {
                            !still_approved(&found, running, book.get(&found.id))
                        }) {
                            stale.push(found.id.clone());
                        }
                        entry.rediscovered(found);
                    }
                    None => {
                        telemetry::note(Event::Discovered);
                        let awaiting = found.manifest.is_ok() && book.get(&found.id).is_none();
                        if awaiting {
                            telemetry::note(Event::AwaitingReview);
                            fresh.push(
                                found
                                    .manifest
                                    .as_ref()
                                    .map(|manifest| manifest.name.clone())
                                    .unwrap_or_default(),
                            );
                        }
                        plugins.insert(
                            found.id.clone(),
                            Entry {
                                found,
                                running: None,
                                failure: None,
                                unsaved: Vec::new(),
                                announced: awaiting,
                            },
                        );
                    }
                }
            }
        }
        for id in &dropped {
            self.retire_leftovers(id);
        }
        for id in &stale {
            self.stop_stale(id);
        }
        if !stale.is_empty() {
            self.plugins
                .lock()
                .retain(|id, entry| entry.running.is_some() || listed.contains(id));
        }
        for name in fresh {
            self.env.toast(
                &format!("{name} wants access"),
                "Review what it can do in Settings › Plugins, then turn it on.",
            );
        }
    }

    fn manifest(&self, id: &str) -> Option<ManifestV3> {
        self.plugins
            .lock()
            .get(id)
            .and_then(|entry| entry.found.manifest.as_ref().ok().cloned())
    }

    fn folder(&self, id: &str) -> Option<PathBuf> {
        self.plugins
            .lock()
            .get(id)
            .map(|entry| entry.found.dir.clone())
    }

    fn effective(&self, id: &str) -> Option<grants::Effective> {
        let manifest = self.manifest(id)?;
        let book = self.book.lock();
        Some(grants::effective(&manifest, book.get(id)?))
    }

    fn start_problem(&self, id: &str) -> Option<&'static str> {
        if self.refuses_in_safe_mode() {
            return Some(super::safe_mode::SAFE_MODE_ON);
        }
        let Some(manifest) = self.manifest(id) else {
            return Some("Couldn't load plugin.json. Check Settings › Plugins for details.");
        };
        let book = self.book.lock();
        let Some(grants) = book.get(id).filter(|grants| !grants.approved.is_empty()) else {
            return Some(
                "Not approved. In Settings › Plugins, review What it gets and turn the plugin on.",
            );
        };
        grants::needs_review(&manifest, Some(grants)).then_some(super::migrate::CHANGED_SINCE)
    }

    pub fn running(&self, id: &str) -> Option<Arc<PluginCtx>> {
        self.plugins.lock().get(id).and_then(|entry| {
            entry
                .running
                .as_ref()
                .map(|running| Arc::clone(&running.ctx))
        })
    }

    pub fn is_running(&self, id: &str) -> bool {
        self.running(id).is_some()
    }

    pub fn ids(&self) -> Vec<String> {
        self.plugins.lock().keys().cloned().collect()
    }

    pub fn enable(self: &Arc<Self>, id: &str) -> Result<(), String> {
        let _serial = self.lifecycle.lock();
        self.enable_locked(id)
    }

    fn enable_locked(self: &Arc<Self>, id: &str) -> Result<(), String> {
        let started = self.start_locked(id);
        if let Err(problem) = &started
            && !self.closing()
        {
            if self.wants_to_run(id)
                && let Some(entry) = self.plugins.lock().get_mut(id)
            {
                entry.failure = Some(problem.clone());
            }
            self.refresh_hot();
        }
        started
    }

    fn start_locked(self: &Arc<Self>, id: &str) -> Result<(), String> {
        if self.closing() {
            return Err(CLOSING.into());
        }
        if self.refuses_in_safe_mode() {
            return Err(super::safe_mode::SAFE_MODE_ON.into());
        }
        if self.is_running(id) {
            return Ok(());
        }
        let started = Instant::now();
        let (dir, source, manifest) = {
            let plugins = self.plugins.lock();
            let entry = plugins
                .get(id)
                .ok_or_else(|| format!("there's no plugin {id}"))?;
            let manifest = entry
                .found
                .manifest
                .clone()
                .map_err(|problems| problems.join("; "))?;
            (entry.found.dir.clone(), entry.found.source, manifest)
        };
        let (manifest, launch_pin) = self.runtime_manifest(id, &dir, manifest)?;
        let effective = {
            let book = self.book.lock();
            let grants = book
                .get(id)
                .ok_or("it hasn't been approved in Settings › Plugins")?;
            grants::effective(&manifest, grants)
        };
        if !effective.enabled {
            return Err("it's turned off or asks for new access".into());
        }
        let storage_dir = host::storage::storage_dir(&self.config.data_dir, id);
        std::fs::create_dir_all(&storage_dir).map_err(|error| {
            format!("Couldn't create the plugin's storage folder. Check its permissions. {error}")
        })?;
        let ctx = PluginCtx::new(CtxParts {
            id: id.to_owned(),
            dir: dir.clone(),
            storage_dir,
            config_dir: self.config.config_dir.clone(),
            manifest: manifest.clone(),
            effective,
            isolated: self.config.isolated,
            env: Arc::clone(&self.env),
            ui: Arc::clone(&self.ui),
            theme: Arc::clone(&self.theme),
            cdp_routes: Arc::clone(&self.cdp_routes),
            journal: Arc::clone(&self.journal),
            profile_gate: Arc::clone(&self.profile_gate),
        });
        let pillars = if pillars::wanted(&manifest) {
            match Pillars::new(&ctx, &self.pillar_shared) {
                Ok(pillars) => {
                    pillars.prime();
                    let parked = Arc::clone(&pillars);
                    ctx.teardown.on_close(Box::new(move || parked.park()));
                    Some(pillars)
                }
                Err(problem) => {
                    ctx.teardown.close();
                    return Err(problem);
                }
            }
        } else {
            None
        };
        let mut modules = host::modules(&ctx, pillars.as_ref());
        modules.extend(self.programs_module(&ctx));
        let widgets = plugin_widgets(&WidgetPolicy {
            tab_viewport: effective.tab_viewport,
            webview_origins: if effective.webview_origins {
                manifest.capabilities.webview.clone()
            } else {
                Vec::new()
            },
        });
        let image_budget = Arc::clone(
            self.image_budgets
                .lock()
                .entry(id.to_owned())
                .or_insert_with(|| {
                    super::image_loader::PluginImageBudget::new(
                        super::image_loader::MAX_PLUGIN_IMAGE_DECODED_BYTES,
                    )
                }),
        );
        let mut config = RuntimeConfig::new(Arc::new(DirectorySource::new(dir.clone())))
            .widgets(Arc::new(widgets))
            .image_loader(super::image_loader::plugin_image_loader(
                &ctx,
                image_budget,
                Arc::clone(&self.file_image_limiter),
            ))
            .carry(crate::counted::stamp, crate::counted::deliver_stamped);
        config.thread_name = format!("ardia-plugin-{id}");
        let started_palette = self.palette.read().clone();
        if let Some(palette) = started_palette.palette.clone() {
            config = config.palette(palette);
        }
        for module in &modules {
            config = config.host_module(module.clone());
        }
        let runtime = match ShellRuntime::spawn(config) {
            Ok(runtime) => runtime,
            Err(error) => {
                ctx.teardown.close();
                telemetry::failed(Failure::Runtime);
                return Err(error.message);
            }
        };
        ctx.attach(&runtime, &modules);
        if let Some(main) = manifest.main.as_deref()
            && let Err(error) = runtime.load_while(main, LOAD_TIMEOUT, || !self.closing())
        {
            ctx.teardown.close();
            self.ui.send(UiOp::Release { owner: ctx.owner() });
            ctx.detach();
            if self.closing() {
                runtime.shutdown(Duration::ZERO);
                return Err(CLOSING.into());
            }
            runtime.shutdown(STOP_TIMEOUT);
            telemetry::failed(Failure::Entrypoint);
            return Err(format!("{main}: {}", error.message));
        }
        self.mount_contributions(&ctx, &runtime);
        let current_palette = self.palette.read();
        let mut plugins = self.plugins.lock();
        let refused = if self.closing() {
            Some(CLOSING.to_owned())
        } else if !plugins.contains_key(id) {
            Some(format!("{id} was removed while it started"))
        } else {
            None
        };
        if let Some(problem) = refused {
            drop(plugins);
            drop(current_palette);
            ctx.teardown.close();
            self.ui.send(UiOp::Release { owner: ctx.owner() });
            ctx.detach();
            runtime.shutdown(if self.closing() {
                Duration::ZERO
            } else {
                STOP_TIMEOUT
            });
            return Err(problem);
        }
        let joined = (Arc::clone(&ctx), runtime.clone());
        if let Some(entry) = plugins.get_mut(id) {
            entry.failure = None;
            entry.running = Some(Running {
                ctx,
                runtime,
                source,
                dir,
                pillars: pillars.clone(),
            });
        }
        drop(plugins);
        if current_palette.revision != started_palette.revision
            && let Some(palette) = current_palette.palette.clone()
        {
            let (ctx, runtime) = joined;
            runtime.set_palette(palette);
            let info = self.theme.read().to_json();
            ctx.emit(host::theme::MODULE, host::theme::CHANGED, &info);
        }
        drop(current_palette);
        self.env.theme_stale();
        if let Some(pillars) = &pillars {
            pillars.start();
        }
        self.refresh_hot();
        let verified_cli = id == super::CONTROL_PLUGIN && launch_pin.is_some();
        self.link_programs(id, launch_pin);
        if verified_cli {
            self.restore_control_after_start(&manifest);
        }
        telemetry::note(Event::Enabled);
        telemetry::took(Timing::Enable, started.elapsed());
        Ok(())
    }

    pub fn disable(&self, id: &str) -> bool {
        let _serial = self.lifecycle.lock();
        self.disable_locked(id)
    }

    fn stop_locked(&self, id: &str, retire: bool) -> bool {
        let running = self
            .plugins
            .lock()
            .get_mut(id)
            .and_then(|entry| entry.running.take());
        let Some(Running {
            ctx,
            runtime,
            pillars,
            ..
        }) = running
        else {
            return false;
        };
        let started = Instant::now();
        if let Some(pillars) = pillars.filter(|_| retire) {
            pillars.retire();
        }
        ctx.teardown.close();
        self.ui.send(UiOp::Release { owner: ctx.owner() });
        ctx.detach();
        if !runtime.shutdown(STOP_TIMEOUT) {
            telemetry::failed(Failure::Teardown);
        }
        self.refresh_hot();
        telemetry::note(Event::Disabled);
        telemetry::took(Timing::Teardown, started.elapsed());
        true
    }

    fn closing(&self) -> bool {
        self.stopped.load(Ordering::Acquire)
    }
}
