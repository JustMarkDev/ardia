use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Weak};
use std::time::Duration;

use ardia_shell::HostModule;
use parking_lot::Mutex;
use serde_json::{Value, json};

use super::bridge::{Bridge, BridgeEvent};
use super::bridge_shim::{self, BridgeConfig};
use super::capabilities::Capability;
use super::contributions::SCRIPTS_NAME;
use super::env::Guard;
use super::extensions::{self, Wanted};
use super::host::PluginCtx;
use super::manifest::ManifestV3;
use super::scripts::ScriptSet;
use super::staging::{self, Owned};
use super::themes::{PluginThemes, Themes};
use super::webkit_bridge::{Inbound, WebKitPlan};

pub const EXTENSIONS_MODULE: &str = "ardia/extensions";
pub const SCRIPTS_MODULE: &str = "ardia/scripts";
pub const MESSAGE: &str = "message";
pub const CONNECTED: &str = "connected";
pub const DISCONNECTED: &str = "disconnected";
pub const CHANGED: &str = "changed";
pub const OVERRIDES: &str = "overrides";
pub const PROFILE_RETRY: Duration = Duration::from_secs(2);
pub const PROFILE_RETRIES: u32 = 30;

pub use super::pillars_shared::{Shared, latest_generation, next_generation, profiles_key};

pub fn wanted(manifest: &ManifestV3) -> bool {
    let caps = &manifest.capabilities;
    caps.has(Capability::Extensions) || caps.scripts.is_some() || manifest.needs_ui_overrides()
}

fn needs_bridge(manifest: &ManifestV3) -> bool {
    let contributions = &manifest.contributions;
    contributions.extensions.iter().any(|decl| !decl.crx) || manifest.capabilities.scripts.is_some()
}

pub struct Pillars {
    pub id: String,
    name: String,
    dir: PathBuf,
    manifest: ManifestV3,
    ui_overrides: bool,
    allow_private: bool,
    webkit_client: Mutex<Option<u64>>,
    shared: Arc<Shared>,
    bridge: Option<Arc<Bridge>>,
    pub scripts: Mutex<ScriptSet>,
    problems: Mutex<Vec<String>>,
    queued: AtomicBool,
    force: AtomicBool,
    forced: Mutex<BTreeSet<String>>,
    retired: AtomicBool,
    waits: AtomicU32,
    generation: u64,
    watch: Mutex<Option<Guard>>,
    profiles_seen: Mutex<Option<String>>,
    ctx: Weak<PluginCtx>,
}

fn emit(ctx: &Weak<PluginCtx>, module: &str, event: &str, payload: &Value) {
    if let Some(ctx) = ctx.upgrade() {
        ctx.emit(module, event, payload);
    }
}

impl Pillars {
    pub fn new(ctx: &Arc<PluginCtx>, shared: &Arc<Shared>) -> Result<Arc<Pillars>, String> {
        let mut manifest = ctx.manifest.clone();
        if !ctx.effective.extensions {
            manifest.capabilities.revoke(Capability::Extensions);
            manifest.contributions.extensions.clear();
        }
        if !ctx.effective.scripts {
            manifest.capabilities.scripts = None;
            manifest.contributions.scripts.clear();
            manifest.contributions.styles.clear();
        }
        let scripts = ScriptSet::from_contributions(&ctx.dir, &manifest.contributions)
            .map_err(|problems| problems.join("; "))?;
        let bridge = if needs_bridge(&manifest) {
            let weak = Arc::downgrade(ctx);
            let events: super::bridge::Events = Arc::new(move |event: BridgeEvent| {
                let name = match &event {
                    BridgeEvent::Connected { .. } => CONNECTED,
                    BridgeEvent::Message { .. } => MESSAGE,
                    BridgeEvent::Disconnected { .. } => DISCONNECTED,
                };
                emit(&weak, EXTENSIONS_MODULE, name, &event.to_json());
            });
            Some(Bridge::start(&ctx.id, events)?)
        } else {
            None
        };
        Ok(Arc::new(Pillars {
            id: ctx.id.clone(),
            name: manifest.name.clone(),
            dir: ctx.dir.clone(),
            ui_overrides: ctx.effective.ui_overrides,
            allow_private: ctx.effective.private_windows,
            webkit_client: Mutex::new(None),
            manifest,
            shared: Arc::clone(shared),
            bridge,
            scripts: Mutex::new(scripts),
            problems: Mutex::new(Vec::new()),
            queued: AtomicBool::new(false),
            force: AtomicBool::new(false),
            forced: Mutex::new(BTreeSet::new()),
            retired: AtomicBool::new(false),
            waits: AtomicU32::new(0),
            generation: next_generation(),
            watch: Mutex::new(None),
            profiles_seen: Mutex::new(None),
            ctx: Arc::downgrade(ctx),
        }))
    }

    pub fn owner(&self) -> String {
        super::host::owner_of(&self.id)
    }

    pub fn bridge(&self) -> Option<&Arc<Bridge>> {
        self.bridge.as_ref()
    }

    pub fn bridge_config(&self) -> Option<BridgeConfig> {
        self.bridge.as_ref().map(|bridge| bridge.config())
    }

    pub fn themes(&self) -> &Arc<Themes> {
        &self.shared.themes
    }

    pub fn manifest(&self) -> &ManifestV3 {
        &self.manifest
    }

    pub fn ui_overrides(&self) -> bool {
        self.ui_overrides
    }

    pub fn is_retired(&self) -> bool {
        self.retired.load(Ordering::Acquire)
    }

    pub fn generation(&self) -> u64 {
        self.generation
    }

    pub fn rearm(self: &Arc<Self>) {
        self.waits.store(0, Ordering::Release);
        self.schedule_sync();
    }

    pub fn modules(self: &Arc<Self>) -> Vec<HostModule> {
        let mut out = Vec::new();
        let declared = self.ctx.upgrade().map(|ctx| ctx.manifest.clone());
        if declared.as_ref().is_some_and(|manifest| {
            needs_bridge(manifest) || !manifest.contributions.extensions.is_empty()
        }) {
            out.push(super::host::extensions::module(self));
        }
        if declared
            .as_ref()
            .is_some_and(|manifest| manifest.capabilities.scripts.is_some())
        {
            out.push(super::host::scripts::module(self));
        }
        out
    }

    pub fn prime(self: &Arc<Self>) {
        if self.ui_overrides && !self.is_retired() {
            let ctx = self.ctx.clone();
            let themes = Arc::clone(&self.shared.themes);
            let id = self.id.clone();
            let listener: super::themes::Listener = Arc::new(move |_: &Value| {
                emit(
                    &ctx,
                    super::host::theme::MODULE,
                    OVERRIDES,
                    &themes.describe(&id),
                );
            });
            self.shared.themes.listen(&self.id, Some(listener));
            self.shared.themes.open(&self.id, self.generation);
            self.shared.themes.replace(
                &self.id,
                Some(self.generation),
                PluginThemes::from_contributions(&self.manifest.contributions.themes),
            );
        }
    }

    pub fn start(self: &Arc<Self>) {
        if self.is_retired() {
            return;
        }
        self.shared.claim(&self.id);
        self.shared.activate(self);
        self.publish_webkit();
        let weak = Arc::downgrade(self);
        let guard = self.shared.env.watch(Box::new(move |state| {
            if let Some(me) = weak.upgrade() {
                me.state_changed(&state);
            }
        }));
        if let Some(state) = self.shared.env.state() {
            self.state_changed(&state);
        }
        *self.watch.lock() = guard;
        self.schedule_sync();
    }

    fn state_changed(self: &Arc<Self>, state: &ardia_state::BrowserState) {
        if self.is_retired() {
            return;
        }
        if self.ui_overrides {
            let host = super::host::browser::active_tab(state, false)
                .and_then(|tab| super::themes::web_host(&tab.url));
            self.shared.themes.set_host(host);
        }
        let seen = profiles_key(state);
        let changed = {
            let mut last = self.profiles_seen.lock();
            let changed = last.as_ref().is_some_and(|last| *last != seen);
            *last = Some(seen);
            changed
        };
        if changed {
            self.schedule_sync();
        }
    }

    fn webkit_inbound(&self) -> Option<Inbound> {
        if !ardia_platform::OsKind::current().is_mac()
            || self.manifest.capabilities.scripts.is_none()
        {
            return None;
        }
        let bridge = self.bridge.as_ref()?;
        let mut client = self.webkit_client.lock();
        let id = match *client {
            Some(id) => id,
            None => {
                let env = Arc::clone(&self.shared.env);
                let owner = self.owner();
                let id = bridge
                    .attach_local(
                        "webkit",
                        Arc::new(move |frame: Value| env.webkit_bridge(&owner, frame)),
                    )
                    .ok()?;
                *client = Some(id);
                id
            }
        };
        let weak = Arc::downgrade(bridge);
        Some(Arc::new(move |frame: Value| {
            if let Some(bridge) = weak.upgrade() {
                bridge.local_incoming(id, &frame);
            }
        }))
    }

    fn publish_webkit(&self) {
        let owner = self.owner();
        if self.is_retired() {
            return self
                .shared
                .env
                .webkit_scripts(&owner, WebKitPlan::cleared(self.generation));
        }
        let inbound = self.webkit_inbound();
        let plugin = inbound.as_ref().map(|_| self.id.as_str());
        let tracking = self.manifest.capabilities.scripts.is_some();
        let set = self.scripts.lock().clone();
        let scripts = set.webkit_tracking(&owner, plugin, tracking);
        let bridge_frames = match inbound {
            Some(_) => set.bridge_frame_rules(),
            None => Vec::new(),
        };
        self.shared.env.webkit_scripts(
            &owner,
            WebKitPlan {
                scripts,
                allow_private: self.allow_private,
                inbound,
                generation: self.generation,
                bridge_frames,
            },
        );
    }

    pub fn scripts_changed(self: &Arc<Self>) {
        self.publish_webkit();
        self.schedule_sync();
    }

    pub fn reload(self: &Arc<Self>) {
        self.force.store(true, Ordering::Release);
        self.schedule_sync();
    }

    pub fn reload_extensions(self: &Arc<Self>, names: BTreeSet<String>) {
        self.forced.lock().extend(names);
        self.schedule_sync();
    }

    pub fn reread_page_assets(self: &Arc<Self>) -> Result<(), String> {
        let fresh = ScriptSet::from_contributions(&self.dir, &self.manifest.contributions)
            .map_err(|problems| problems.join("; "))?;
        {
            let mut scripts = self.scripts.lock();
            *scripts = merged_with_runtime(fresh, &scripts)?;
        }
        self.scripts_changed();
        Ok(())
    }

    pub fn schedule_sync(self: &Arc<Self>) {
        if self.is_retired() || self.queued.swap(true, Ordering::AcqRel) {
            return;
        }
        let me = Arc::clone(self);
        if !self.shared.lane.push(Box::new(move || {
            me.queued.store(false, Ordering::Release);
            me.sync_now();
        })) {
            self.queued.store(false, Ordering::Release);
        }
    }

    fn stage_all(
        &self,
        config: Option<&BridgeConfig>,
        foreign: &extensions::Foreign,
        problems: &mut Vec<String>,
    ) -> (Vec<Wanted>, BTreeSet<String>) {
        let data_dir = &self.shared.data_dir;
        let mut wanted = Vec::new();
        let mut declared = BTreeSet::new();
        for decl in &self.manifest.contributions.extensions {
            let Some(folder) = staging::staged_dir(data_dir, &self.id, &decl.name) else {
                continue;
            };
            declared.insert(decl.name.clone());
            let target = if decl.crx {
                folder.with_extension("crx")
            } else {
                folder
            };
            let journaled = self.shared.journal.lock().ids_of(&self.id, &decl.name);
            let staged = staging::stage_prepared(&self.dir, &decl.path, &target, |next| {
                if super::extension_access::permissions(next, decl.crx)? != decl.permissions {
                    return Err("extension permissions changed; review plugin access again".into());
                }
                if let Some(config) = config.filter(|_| !decl.crx) {
                    bridge_shim::inject(next, config, &decl.name)?;
                }
                extensions::vet(next, &target, decl.crx, &journaled, foreign)
            });
            match staged {
                Ok(()) => wanted.push(Wanted {
                    name: decl.name.clone(),
                    digest: staging::digest(&target),
                    path: target,
                    crx: decl.crx,
                }),
                Err(problem) => problems.push(format!("{}: {problem}", decl.name)),
            }
        }
        let set = self.scripts.lock().clone();
        if !set.is_empty()
            && let Some(target) = staging::staged_dir(data_dir, &self.id, SCRIPTS_NAME)
        {
            declared.insert(SCRIPTS_NAME.to_owned());
            let staged =
                staging::write_tree(&target, &set.synthesize(&self.id, &self.name, config));
            match staged {
                Ok(()) => wanted.push(Wanted {
                    name: SCRIPTS_NAME.to_owned(),
                    digest: staging::digest(&target),
                    path: target,
                    crx: false,
                }),
                Err(problem) => problems.push(format!("page scripts: {problem}")),
            }
        }
        (wanted, declared)
    }

    pub fn sync_now(self: &Arc<Self>) {
        if self.is_retired() {
            return;
        }
        let nothing = self.manifest.contributions.extensions.is_empty()
            && self.scripts.lock().is_empty()
            && !self.shared.journal.lock().holds(&self.id);
        if nothing || self.shared.is_safe() {
            self.forced.lock().clear();
            return;
        }
        if self.shared.env.extension_profiles().is_empty() {
            if self.waits.fetch_add(1, Ordering::AcqRel) < PROFILE_RETRIES {
                let me = Arc::clone(self);
                crate::counted::schedule_under("ardia-plugins-v3-sync", PROFILE_RETRY, move || {
                    me.schedule_sync()
                });
            }
            return;
        }
        self.waits.store(0, Ordering::Release);
        let forced = std::mem::take(&mut *self.forced.lock());
        let mut problems = Vec::new();
        let config = self.bridge_config();
        let host = self.shared.host();
        let foreign = staging::plugin_dir(&self.shared.data_dir, &self.id)
            .map(|root| extensions::foreign_ids(&host, &self.shared.journal, &root))
            .unwrap_or_default();
        let (wanted, declared) = self.stage_all(config.as_ref(), &foreign, &mut problems);
        let everything = self.force.swap(false, Ordering::AcqRel);
        let cleared = if everything {
            self.shared.journal.lock().clear_digests(&self.id)
        } else if forced.is_empty() {
            Ok(())
        } else {
            self.shared
                .journal
                .lock()
                .clear_named_digests(&self.id, &forced)
        };
        if let Err(problem) = cleared {
            problems.push(problem);
        }
        let synced = extensions::sync(
            &host,
            &self.shared.journal,
            &self.shared.data_dir,
            &self.id,
            &wanted,
            &declared,
        );
        problems.extend(synced.problems);
        for problem in &problems {
            log::warn!(target: "ardia_app::plugins::v3", "{}: {problem}", self.id);
        }
        *self.problems.lock() = problems;
        emit(&self.ctx, EXTENSIONS_MODULE, CHANGED, &self.status());
    }

    pub fn owned(&self) -> Vec<Owned> {
        self.shared.journal.lock().of(&self.id)
    }

    pub fn status(&self) -> Value {
        let problems = self.problems.lock().clone();
        json!({
            "extensions": owned_json(&self.owned()),
            "clients": self.bridge.as_ref().map(|bridge| bridge.clients()).unwrap_or_default(),
            "problems": problems,
        })
    }

    fn stop_live(&self) {
        self.watch.lock().take();
        self.shared.deactivate(self);
        self.shared.themes.clear(&self.id);
        self.shared
            .env
            .webkit_scripts(&self.owner(), WebKitPlan::cleared(self.generation));
        if let Some(bridge) = &self.bridge {
            bridge.close();
        }
    }

    pub fn retire(&self) {
        if self.retired.swap(true, Ordering::AcqRel) {
            return;
        }
        self.stop_live();
        self.shared.retire_plugin(&self.id, self.generation);
    }

    pub fn park(&self) {
        if self.retired.swap(true, Ordering::AcqRel) {
            return;
        }
        self.stop_live();
    }
}

pub fn merged_with_runtime(fresh: ScriptSet, current: &ScriptSet) -> Result<ScriptSet, String> {
    let mut next = fresh;
    for script in current.scripts.iter().filter(|script| script.runtime) {
        next.put_script(script.clone())?;
    }
    for style in current.styles.iter().filter(|style| style.runtime) {
        next.put_style(style.clone())?;
    }
    Ok(next)
}

fn owned_json(owned: &[Owned]) -> Value {
    Value::Array(
        owned
            .iter()
            .map(|owned| json!({ "name": owned.name, "profile": owned.profile, "id": owned.id }))
            .collect(),
    )
}
