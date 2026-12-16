use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use ardia_state::{Action, TabId};
use parking_lot::Mutex;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::bridge_shim::BridgeConfig;
use super::env::{DevtoolsOp, Done, Guard, V3Env, Watcher};
use super::extensions::{self, ExtensionHost, Wanted};
use super::extensions_round::same_path;
use super::manager::{Manager, ManagerConfig};
use super::staging::{self, Owned};
use super::test_support::Quiet;

pub const WAIT: Duration = Duration::from_secs(20);
pub const PLUGIN: &str = "ext-only";
pub const NO_LIST: &str = "the engine is restarting";

pub type Hook =
    Arc<dyn Fn(&FakeEngine, &str, &str, &Value) -> Option<Result<Value, String>> + Send + Sync>;

pub fn fake_id(seed: &str) -> String {
    Sha256::digest(seed.as_bytes())
        .iter()
        .take(16)
        .flat_map(|byte| [byte >> 4, byte & 15])
        .map(|nibble| char::from(b'a' + nibble))
        .collect()
}

#[derive(Default)]
pub struct FakeEngine {
    pub profiles: Mutex<Vec<String>>,
    pub installed: Mutex<BTreeMap<String, Vec<(String, String)>>>,
    pub calls: Mutex<Vec<(String, String)>>,
    pub disabled: Mutex<BTreeSet<(String, String)>>,
    pub refused: Mutex<BTreeMap<String, String>>,
    pub location: Mutex<String>,
    pub hook: Mutex<Option<Hook>>,
}

impl FakeEngine {
    pub fn with_profiles(profiles: &[&str]) -> Arc<FakeEngine> {
        let engine = FakeEngine::default();
        *engine.profiles.lock() = profiles.iter().map(|p| (*p).to_owned()).collect();
        Arc::new(engine)
    }

    pub fn load(&self, profile: &str, id: &str, path: &str) {
        self.installed
            .lock()
            .entry(profile.to_owned())
            .or_default()
            .push((id.to_owned(), path.to_owned()));
    }

    pub fn refuse(&self, service: &str, error: &str) {
        self.refused
            .lock()
            .insert(service.to_owned(), error.to_owned());
    }

    pub fn allow(&self, service: &str) {
        self.refused.lock().remove(service);
    }

    pub fn on_call(
        &self,
        hook: impl Fn(&FakeEngine, &str, &str, &Value) -> Option<Result<Value, String>>
        + Send
        + Sync
        + 'static,
    ) {
        *self.hook.lock() = Some(Arc::new(hook));
    }

    pub fn ids(&self, profile: &str) -> Vec<String> {
        self.installed
            .lock()
            .get(profile)
            .map(|list| list.iter().map(|(id, _)| id.clone()).collect())
            .unwrap_or_default()
    }

    pub fn total(&self) -> usize {
        self.installed.lock().values().map(Vec::len).sum()
    }

    pub fn enabled(&self, profile: &str, id: &str) -> bool {
        !self
            .disabled
            .lock()
            .contains(&(profile.to_owned(), id.to_owned()))
    }

    pub fn calls_to(&self, service: &str) -> usize {
        self.calls
            .lock()
            .iter()
            .filter(|(_, called)| called == service)
            .count()
    }

    pub fn answer(&self, profile: &str, service: &str, args: &Value) -> Result<Value, String> {
        self.calls
            .lock()
            .push((profile.to_owned(), service.to_owned()));
        if let Some(error) = self.refused.lock().get(service) {
            return Err(error.clone());
        }
        let hook = self.hook.lock().clone();
        if let Some(reply) = hook.and_then(|hook| hook(self, profile, service, args)) {
            return reply;
        }
        let location = self.location.lock().clone();
        let mut installed = self.installed.lock();
        let list = installed.entry(profile.to_owned()).or_default();
        let text = |key: &str| {
            args.get(key)
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned()
        };
        match service {
            extensions::LIST => Ok(json!({
                "extensions": list.iter().map(|(id, path)| json!({
                    "id": id,
                    "path": path,
                    "location": location,
                    "enabled": self.enabled(profile, id),
                })).collect::<Vec<_>>()
            })),
            extensions::INSTALL | extensions::INSTALL_CRX => {
                let path = text("path");
                let id = if service == extensions::INSTALL_CRX {
                    let bytes = std::fs::read(&path).map_err(|e| e.to_string())?;
                    super::crx::id_from_bytes(&bytes)
                        .unwrap_or_else(|_| fake_id(&String::from_utf8_lossy(&bytes)))
                } else {
                    super::crx::unpacked_id(Path::new(&path), Path::new(&path))
                        .unwrap_or_else(|_| fake_id(&path))
                };
                if !list.iter().any(|(known, _)| *known == id) {
                    list.push((id.clone(), path));
                }
                Ok(json!({ "id": id }))
            }
            extensions::RELOAD => {
                let (_, at) = list
                    .iter()
                    .find(|(id, _)| *id == text("id"))
                    .ok_or_else(|| extensions::NOT_INSTALLED.to_owned())?;
                let expected = text("path");
                (expected.is_empty() || same_path(at, Path::new(&expected)))
                    .then(|| json!({}))
                    .ok_or_else(|| extensions::MOVED_FOLDER.into())
            }
            extensions::UNINSTALL => {
                let before = list.len();
                list.retain(|(id, _)| *id != text("id"));
                (before != list.len())
                    .then(|| json!({}))
                    .ok_or_else(|| extensions::NOT_INSTALLED.into())
            }
            super::suspension::SET_ENABLED => {
                let id = text("id");
                if !list.iter().any(|(known, _)| *known == id) {
                    return Err(extensions::NOT_INSTALLED.into());
                }
                let key = (profile.to_owned(), id);
                if args.get("enabled").and_then(Value::as_bool) == Some(true) {
                    self.disabled.lock().remove(&key);
                } else {
                    self.disabled.lock().insert(key);
                }
                Ok(json!({}))
            }
            other => Err(format!("{other} isn't faked")),
        }
    }
}

impl ExtensionHost for FakeEngine {
    fn profiles(&self) -> Vec<String> {
        self.profiles.lock().clone()
    }

    fn call(&self, profile: &str, service: &str, args: Value) -> Result<Value, String> {
        self.answer(profile, service, &args)
    }
}

pub struct EngineEnv {
    pub engine: Arc<FakeEngine>,
}

impl V3Env for EngineEnv {
    fn state(&self) -> Option<Arc<ardia_state::BrowserState>> {
        None
    }

    fn watch(&self, _changed: Watcher) -> Option<Guard> {
        None
    }

    fn dispatch(&self, _action: Action) -> Result<Option<TabId>, String> {
        Err("no browser in tests".into())
    }

    fn control(&self, method: &str, _params: Value, done: Done) {
        done(Err(format!("{method} isn't served in tests")));
    }

    fn devtools(&self, _op: DevtoolsOp, done: Done) {
        done(Err("no DevTools in tests".into()));
    }

    fn changed(&self) {}

    fn toast(&self, _title: &str, _message: &str) {}

    fn engine_call(&self, profile: &str, service: &str, args: Value, done: Done) {
        done(self.engine.answer(profile, service, &args));
    }

    fn extension_profiles(&self) -> Vec<String> {
        self.engine.profiles.lock().clone()
    }
}

pub fn owned(plugin: &str, name: &str, profile: &str, id: &str) -> Owned {
    Owned {
        plugin: plugin.into(),
        name: name.into(),
        profile: profile.into(),
        id: id.into(),
        digest: "old".into(),
        crx: false,
    }
}

pub fn config() -> BridgeConfig {
    BridgeConfig {
        port: 4242,
        token: "a".repeat(64),
        plugin_id: "p".into(),
    }
}

pub fn write(path: &Path, bytes: &(impl AsRef<[u8]> + ?Sized)) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, bytes).unwrap();
}

pub fn wanted_at(name: &str, target: &Path, crx: bool) -> Wanted {
    Wanted {
        name: name.into(),
        digest: staging::digest(target),
        path: target.to_path_buf(),
        crx,
    }
}

pub fn plugin(data: &Path, extra: Value) {
    let dir = data.join("Plugins").join(PLUGIN);
    std::fs::create_dir_all(dir.join("ext")).unwrap();
    let mut caps = json!({ "extensions": true });
    if let (Some(caps), Some(extra)) = (caps.as_object_mut(), extra.as_object()) {
        caps.extend(extra.clone());
    }
    let manifest = json!({
        "manifest": 3, "id": PLUGIN, "name": "Ext Only", "main": "main.ts", "capabilities": caps,
        "contributes": { "extensions": [{ "name": "companion", "path": "ext" }] },
    });
    std::fs::write(dir.join("plugin.json"), manifest.to_string()).unwrap();
    std::fs::write(dir.join("main.ts"), "export {};\n").unwrap();
    std::fs::write(
        dir.join("ext/manifest.json"),
        r#"{"manifest_version":3,"name":"E","version":"1","background":{"service_worker":"bg.js"}}"#,
    )
    .unwrap();
    std::fs::write(dir.join("ext/bg.js"), "1").unwrap();
}

pub fn manager(
    data: &Path,
    config: &Path,
    engine: &Arc<FakeEngine>,
    persist: bool,
) -> Arc<Manager> {
    Manager::new(
        ManagerConfig::isolated(data, config, persist),
        Arc::new(EngineEnv {
            engine: Arc::clone(engine),
        }),
        Arc::new(Quiet),
    )
}
