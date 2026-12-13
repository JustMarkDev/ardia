use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use ardia_shell::{MountSpec, ShellRuntime, ThemePalette};
use ardia_telemetry::plugins_v3::{self as telemetry, Event};
use ardia_ui::chrome_slots::SlotId;
use ardia_ui::plugins::disclosure::{AccessDisclosure, AccessToggle, ToggleState};
use serde_json::json;

use super::super::discovery;
use super::super::grants;
use super::super::host::{self, PluginCtx, ThemeInfo};
use super::super::manifest::{MANIFEST_FILE, valid_id};
use super::super::pillars::Pillars;
use super::super::ui::{DockMount, ShortcutBind, SlotMount, UiOp, ViewMount};
use super::{
    Manager, PushedPalette, Running, SHUTDOWN_BUDGET, STALE_REVIEW, STOP_TIMEOUT, WorkGuard,
};

impl Manager {
    pub fn set_grant(&self, id: &str, toggle: AccessToggle, on: bool) -> Result<bool, String> {
        self.grant(id, toggle, on, None).0
    }

    pub(super) fn grant(
        &self,
        id: &str,
        toggle: AccessToggle,
        on: bool,
        reviewed: Option<&str>,
    ) -> (Result<bool, String>, u64) {
        let (changed, landed) = self.write_book_at(|book| {
            let manifest = self.manifest(id);
            if on && let Some(reviewed) = reviewed {
                let matches = |manifest: &super::super::manifest::ManifestV3| {
                    manifest.capability_hash() == reviewed
                };
                let on_disk = self
                    .folder(id)
                    .and_then(|dir| discovery::load(&dir, id))
                    .and_then(Result::ok);
                if !manifest.as_ref().is_some_and(matches) || !on_disk.as_ref().is_some_and(matches)
                {
                    return Err(super::STALE_REVIEW.to_owned());
                }
            }
            match manifest {
                Some(manifest) => book.set(&manifest, toggle, on),
                None if toggle == AccessToggle::Enabled && !on => book.turn_off(id),
                None => Ok(false),
            }
        });
        if changed == Ok(true) {
            telemetry::note(Event::GrantChanged);
        }
        (changed, landed)
    }

    pub(super) fn watched_paths(&self) -> Vec<String> {
        let mut all = Vec::new();
        for (root, _) in self.roots() {
            let shown = root.to_string_lossy().into_owned();
            if !all.contains(&shown) {
                all.push(shown);
            }
            if let Ok(entries) = std::fs::read_dir(&root) {
                for entry in entries.flatten() {
                    let path = entry.path();
                    let linked = std::fs::symlink_metadata(&path)
                        .is_ok_and(|meta| meta.file_type().is_symlink());
                    if let Some(target) =
                        linked.then(|| std::fs::canonicalize(&path).ok()).flatten()
                    {
                        let target = target.to_string_lossy().into_owned();
                        if !all.contains(&target) {
                            all.push(target);
                        }
                    }
                }
            }
        }
        all.sort();
        all
    }

    pub fn watch_folders(self: &Arc<Self>) {
        if self.closing() {
            return;
        }
        let weak = Arc::downgrade(self);
        let telemetry = ardia_telemetry::scope::Carried::here();
        let watcher = Arc::new(crate::folder_watch::FolderWatcher::new(Box::new(
            move |_changed| {
                if let Some(manager) = weak.upgrade()
                    && !manager.closing()
                {
                    telemetry.run(|| {
                        manager.rediscover();
                        manager.env.changed();
                        let current = manager.folder_watch.lock().clone();
                        if let Some(watcher) = current {
                            watcher.watch(manager.watched_paths());
                        }
                    });
                }
            },
        )));
        watcher.watch(self.watched_paths());
        let previous = {
            let mut slot = self.folder_watch.lock();
            if self.closing() {
                drop(slot);
                watcher.stop();
                return;
            }
            slot.replace(watcher)
        };
        if let Some(previous) = previous {
            previous.stop();
        }
    }

    pub fn rediscover(self: &Arc<Self>) {
        let _serial = self.lifecycle.lock();
        let broken: Vec<String> = self
            .plugins
            .lock()
            .iter()
            .filter(|(_, entry)| entry.found.manifest.is_err() && entry.running.is_none())
            .map(|(id, _)| id.clone())
            .collect();
        self.discover_locked();
        for id in broken {
            let fixed = self
                .effective(&id)
                .is_some_and(|effective| effective.enabled);
            if fixed
                && !self.is_running(&id)
                && !self.refuses_in_safe_mode()
                && !self.closing()
                && let Err(problem) = self.enable_locked(&id)
            {
                log::warn!(target: "ardia_app::plugins::v3", "{id} didn't start after its plugin.json was fixed: {problem}");
            }
        }
        self.refresh_hot();
    }

    pub fn install_from(self: &Arc<Self>, source: &Path) -> Result<String, String> {
        let text = discovery::read_manifest_text(source)
            .ok_or_else(|| format!("{} has no readable {MANIFEST_FILE}", source.display()))?;
        let mut manifest =
            super::super::manifest::parse(&text).map_err(|problems| problems.join("; "))?;
        super::super::extension_access::load(source, &mut manifest)?;
        let target = self.roots()[0].0.join(&manifest.id);
        let _serial = self.lifecycle.lock();
        self.stop_locked(&manifest.id, false);
        let staged = target.with_extension("installing");
        let _ = std::fs::remove_dir_all(&staged);
        super::super::staging::copy_tree(source, &staged).inspect_err(|_| {
            let _ = std::fs::remove_dir_all(&staged);
        })?;
        let _ = std::fs::remove_dir_all(&target);
        std::fs::rename(&staged, &target).map_err(|error| error.to_string())?;
        self.discover_locked();
        self.retire_leftovers(&manifest.id);
        self.env.changed();
        Ok(manifest.id)
    }

    pub fn uninstall(&self, id: &str) -> Result<(), String> {
        let _serial = self.lifecycle.lock();
        self.uninstall_locked(id)
    }

    pub(super) fn uninstall_locked(&self, id: &str) -> Result<(), String> {
        if !valid_id(id) {
            return Err(format!("{id:?} isn't a plugin id"));
        }
        self.disable_locked(id);
        self.unlink_programs(id, true);
        let installed = self.roots()[0].0.join(id);
        if installed.is_dir() {
            std::fs::remove_dir_all(&installed).map_err(|error| error.to_string())?;
        }
        let forgotten = self.write_book(|book| book.forget(id));
        self.plugins.lock().remove(id);
        self.discover_locked();
        self.env.changed();
        forgotten
    }

    pub fn shutdown(&self) -> usize {
        self.stopped.store(true, Ordering::Release);
        let deadline = Instant::now() + SHUTDOWN_BUDGET;
        self.stop_hot_reload();
        let _ = self.journal_watch.lock().take();
        self.journal.flush_until(deadline);
        super::super::crash_guard::mark_healthy(
            &super::super::crash_guard::path(&self.config.data_dir),
            ardia_shell::diagnostics::now_ms(),
        );
        let watcher = self.folder_watch.lock().take();
        let (stopped, waiting) = std::sync::mpsc::channel();
        let mut stopping = 0;
        if let Some(watcher) = watcher {
            let stopped = stopped.clone();
            let started = crate::counted::thread_under(
                "ardia-plugins-v3-unwatch",
                crate::counted::token(),
                move || {
                    watcher.stop();
                    drop(watcher);
                    let _ = stopped.send(());
                },
            );
            stopping += usize::from(started.is_ok());
        }
        let serial = self.lifecycle.try_lock_until(deadline);
        if serial.is_none() {
            log::warn!(target: "ardia_app::plugins::v3", "a plugin was still starting when Ardia closed");
        }
        let all: Vec<Running> = self
            .plugins
            .lock()
            .values_mut()
            .filter_map(|entry| entry.running.take())
            .collect();
        let count = all.len();
        for Running { ctx, runtime, .. } in all {
            let ui = Arc::clone(&self.ui);
            let stopped = stopped.clone();
            let started = crate::counted::thread_under(
                "ardia-plugins-v3-stop",
                crate::counted::token(),
                move || {
                    ctx.teardown.close();
                    ui.send(UiOp::Release { owner: ctx.owner() });
                    ctx.detach();
                    runtime.shutdown(STOP_TIMEOUT);
                    let _ = stopped.send(());
                },
            );
            stopping += usize::from(started.is_ok());
        }
        drop(stopped);
        for _ in 0..stopping {
            let left = deadline.saturating_duration_since(Instant::now());
            if waiting.recv_timeout(left).is_err() {
                break;
            }
        }
        drop(serial);
        self.pillar_shared.stop();
        if count > 0 {
            telemetry::note_many(Event::ShutDown, count as u64);
        }
        count
    }

    pub fn route_cdp(&self, payload: &serde_json::Value) -> bool {
        self.cdp_routes.route(payload)
    }

    pub fn fire(&self, owner: &str, command: &str) -> bool {
        let Some(ctx) = host::id_of_owner(owner).and_then(|id| self.running(id)) else {
            return false;
        };
        self.deliver(&ctx, command)
    }

    pub fn deliver(&self, ctx: &PluginCtx, command: &str) -> bool {
        if self.commands_paused() {
            return false;
        }
        let payload = json!({ "command": command });
        let shortcut = ctx.emit(host::shortcuts::MODULE, host::shortcuts::FIRED, &payload);
        let chrome = ctx.emit(host::chrome::MODULE, host::chrome::COMMAND, &payload);
        shortcut || chrome
    }

    pub fn declared_commands(&self) -> Vec<super::super::commands::Declared> {
        self.plugins
            .lock()
            .values()
            .filter_map(|entry| entry.running.as_ref())
            .flat_map(|running| super::super::commands::listed(&running.ctx.manifest))
            .collect()
    }

    pub fn resolve_declared(&self, target: &str) -> super::super::commands::Resolved {
        super::super::commands::resolve(&self.declared_commands(), target)
    }

    pub fn run_declared(
        &self,
        ctx: &PluginCtx,
        found: &super::super::commands::Declared,
    ) -> Result<(), String> {
        if self.deliver(ctx, &found.command) {
            ardia_telemetry::counts::count("plugin_commands_run_from_control");
            Ok(())
        } else {
            Err(format!("{} didn't take {}.", found.plugin, found.command))
        }
    }

    pub fn set_theme(&self, palette: ThemePalette, dark: bool) -> bool {
        let mut pushed = self.palette.write();
        self.pillar_shared.themes.set_dark(dark);
        let info = {
            let mut theme = self.theme.write();
            let info = theme_info(&palette, dark, theme.revision + 1);
            if theme.dark == info.dark && theme.tokens == info.tokens {
                return false;
            }
            *theme = info.clone();
            info
        };
        *pushed = PushedPalette {
            palette: Some(palette.clone()),
            revision: info.revision,
        };
        let running: Vec<(Arc<PluginCtx>, ShellRuntime)> = self
            .plugins
            .lock()
            .values()
            .filter_map(|entry| {
                entry
                    .running
                    .as_ref()
                    .map(|running| (Arc::clone(&running.ctx), running.runtime.clone()))
            })
            .collect();
        for (ctx, runtime) in running {
            runtime.set_palette(palette.clone());
            ctx.emit(host::theme::MODULE, host::theme::CHANGED, &info.to_json());
        }
        true
    }

    pub fn has_running(&self) -> bool {
        self.plugins
            .lock()
            .values()
            .any(|entry| entry.running.is_some())
    }

    pub fn disclosures(&self) -> Vec<AccessDisclosure> {
        let book = self.book.lock();
        self.plugins
            .lock()
            .values()
            .map(|entry| {
                let mut card = match entry.found.manifest.as_ref() {
                    Ok(manifest) => AccessDisclosure {
                        id: manifest.id.clone(),
                        title: manifest.name.clone(),
                        version: manifest.version.clone(),
                        description: manifest.description.clone(),
                        items: grants::access_items(manifest),
                        toggles: grants::toggles(manifest, book.get(&manifest.id)),
                        running: entry.running.is_some(),
                        needs_review: (entry.announced && book.get(&manifest.id).is_none())
                            || grants::needs_review(manifest, book.get(&manifest.id)),
                        problems: entry.problems(),
                        capability_hash: manifest.capability_hash(),
                    },
                    Err(problems) => AccessDisclosure {
                        id: entry.found.id.clone(),
                        title: entry.found.id.clone(),
                        problems: problems.clone(),
                        ..AccessDisclosure::default()
                    },
                };
                if entry.running.is_some() {
                    keep_off_switch(&mut card);
                }
                card
            })
            .collect()
    }

    pub(super) fn mount_contributions(&self, ctx: &Arc<PluginCtx>, runtime: &ShellRuntime) {
        let owner = ctx.owner();
        let manifest = &ctx.manifest;
        if ctx.effective.private_windows {
            self.ui.send(UiOp::PrivateWindows {
                owner: owner.clone(),
                allowed: true,
            });
        }
        let live = Some(Arc::downgrade(ctx));
        let view = |path: &str, export: &str| ViewMount {
            owner: owner.clone(),
            runtime: runtime.clone(),
            spec: MountSpec::new(path).export(export),
            live: live.clone(),
        };
        for dock in &manifest.docks {
            self.ui.send(UiOp::Dock(
                Box::new(DockMount {
                    view: view(&dock.view, &dock.export),
                    id: dock.id.clone(),
                    title: dock.title.clone(),
                    edge: dock.edge,
                }),
                None,
            ));
        }
        for slot in &manifest.slots {
            if slot.slot == SlotId::WindowRoot && !ctx.effective.window_root {
                continue;
            }
            self.ui.send(UiOp::Slot(
                Box::new(SlotMount {
                    key: slot.key.clone(),
                    view: view(&slot.view, &slot.export),
                    slot: slot.slot,
                    mode: slot.mode,
                    priority: slot.priority,
                    policy: host::chrome::policy(ctx),
                }),
                None,
            ));
        }
        let commands = super::super::commands::listed(manifest);
        if !commands.is_empty() {
            self.ui.send(UiOp::Commands {
                owner: owner.clone(),
                commands: commands
                    .into_iter()
                    .map(|declared| (declared.command, declared.title))
                    .collect(),
                live: live.clone(),
            });
        }
        for shortcut in &manifest.shortcuts {
            self.ui.send(UiOp::Bind(
                Box::new(ShortcutBind {
                    owner: owner.clone(),
                    command: shortcut.command.clone(),
                    keys: shortcut.keys.clone(),
                    when: shortcut.when.clone(),
                    live: live.clone(),
                }),
                None,
            ));
        }
    }

    pub fn set_toggle(
        self: &Arc<Self>,
        id: &str,
        toggle: AccessToggle,
        on: bool,
        reviewed: &str,
    ) -> bool {
        let (saved, landed) = self.grant(id, toggle, on, Some(reviewed));
        match &saved {
            Err(problem) if problem == STALE_REVIEW => {
                self.env.toast("Plugin access wasn't saved", STALE_REVIEW);
                self.env.changed();
                self.refresh_in_background();
                return false;
            }
            Err(problem) => self.report(id, problem, landed),
            Ok(_) => {}
        }
        let stops_a_running_one = toggle == AccessToggle::Enabled && !on && self.is_running(id);
        if saved == Ok(false) && !stops_a_running_one {
            return false;
        }
        self.apply_in_background(id);
        true
    }

    pub fn turn_on_with_access(self: &Arc<Self>, id: &str, reviewed: Option<&str>) -> bool {
        let Some(manifest) = self.manifest(id) else {
            log::warn!(target: "ardia_app::plugins::v3", "{id} didn't turn on: check plugin.json in Settings › Plugins");
            return false;
        };
        let hash = manifest.capability_hash();
        let on_disk = self
            .folder(id)
            .and_then(|dir| discovery::load(&dir, id))
            .and_then(Result::ok);
        let current = reviewed.is_none_or(|seen| seen == hash)
            && on_disk.is_some_and(|found| found.capability_hash() == hash);
        if !current {
            log::warn!(target: "ardia_app::plugins::v3", "{id} didn't turn on: {STALE_REVIEW}");
            self.env.toast("Plugin access wasn't saved", STALE_REVIEW);
            self.env.changed();
            self.refresh_in_background();
            return false;
        }
        let (saved, landed) = self.write_book_at(|book| book.turn_on_with_access(&manifest));
        match &saved {
            Err(problem) => self.report(id, problem, landed),
            Ok(true) => telemetry::note(Event::GrantChanged),
            Ok(false) => {}
        }
        if saved.is_err() {
            return false;
        }
        if saved == Ok(true) || !self.is_running(id) {
            self.apply_in_background(id);
        }
        true
    }

    fn apply_in_background(self: &Arc<Self>, id: &str) {
        let guard = WorkGuard::enter(self);
        let id = id.to_owned();
        let applied =
            crate::counted::thread_under("ardia-plugins-v3", crate::counted::token(), move || {
                let guard = guard;
                if let Err(problem) = guard.0.reconcile(&id) {
                    log::warn!(target: "ardia_app::plugins::v3", "{id}: {problem}");
                }
                guard.0.env.changed();
            });
        if applied.is_err() {
            log::warn!(target: "ardia_app::plugins::v3", "couldn't apply a plugin grant change");
        }
    }

    pub(super) fn refresh_in_background(self: &Arc<Self>) {
        let guard = WorkGuard::enter(self);
        let spawned =
            crate::counted::thread_under("ardia-plugins-v3", crate::counted::token(), move || {
                let guard = guard;
                guard.0.discover();
                guard.0.env.changed();
            });
        if spawned.is_err() {
            log::warn!(target: "ardia_app::plugins::v3", "couldn't refresh plugin manifests");
        }
    }

    pub(in super::super) fn report(&self, id: &str, problem: &str, failed_at: u64) {
        log::warn!(target: "ardia_app::plugins::v3", "{id}: couldn't save access: {problem}");
        let book = self.book.lock();
        if book.landed() == failed_at
            && let Some(entry) = self.plugins.lock().get_mut(id)
            && !entry.unsaved.iter().any(|known| known == problem)
        {
            entry.unsaved.push(problem.to_owned());
        }
        drop(book);
        self.env.toast("Plugin access wasn't saved", problem);
        self.env.changed();
    }

    pub fn pillars(&self, id: &str) -> Option<Arc<Pillars>> {
        self.plugins
            .lock()
            .get(id)
            .and_then(|entry| entry.running.as_ref())
            .and_then(|running| running.pillars.clone())
    }

    pub(super) fn discovered(&self) -> Vec<super::super::discovery::Found> {
        let mut found = super::super::discovery::discover(&self.roots());
        let known = self
            .plugins
            .lock()
            .iter()
            .map(|(id, entry)| (id.clone(), entry.found.dir.clone(), entry.found.source))
            .collect();
        super::super::discovery::keep_broken(&mut found, known);
        found
    }

    pub fn active_tab_url(&self) -> Option<String> {
        let state = self.env.state()?;
        super::super::host::browser::active_tab(&state, false).map(|tab| tab.url)
    }

    pub fn settle_extensions(&self, within: Duration) -> bool {
        self.pillar_shared.lane.settle(within)
    }

    pub fn themes(&self) -> Arc<super::super::themes::Themes> {
        Arc::clone(&self.pillar_shared.themes)
    }
}

fn hex(color: gpui::Hsla) -> String {
    let rgba = gpui::Rgba::from(color);
    let byte = |value: f32| (value.clamp(0.0, 1.0) * 255.0).round() as u8;
    format!(
        "#{:02x}{:02x}{:02x}{:02x}",
        byte(rgba.r),
        byte(rgba.g),
        byte(rgba.b),
        byte(rgba.a)
    )
}

pub fn theme_info(palette: &ThemePalette, dark: bool, revision: u64) -> ThemeInfo {
    let mut tokens: Vec<(String, String)> = palette
        .names()
        .filter_map(|name| palette.get(name).map(|color| (name.to_owned(), hex(color))))
        .collect();
    tokens.sort();
    ThemeInfo {
        dark,
        tokens,
        revision,
    }
}

fn keep_off_switch(card: &mut AccessDisclosure) {
    card.running = true;
    let on = ToggleState {
        toggle: AccessToggle::Enabled,
        on: true,
        available: true,
    };
    card.toggles
        .retain(|state| state.toggle != AccessToggle::Enabled);
    card.toggles.insert(0, on);
}
