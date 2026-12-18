use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::Write as _;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Weak};

use ardia_platform::OsKind;
use ardia_shell::{HostModule, Signature};
use parking_lot::Mutex;
use serde_json::{Value, json};

use super::{PluginCtx, STOPPED, options_arg, text_arg};

pub const STORAGE_FOLDER: &str = "PluginStorage";
pub const STORAGE_FILE: &str = "kv.json";
pub const PROFILES_FOLDER: &str = "profiles";
pub const FILES_FOLDER: &str = "files";
pub const MAX_KEY_BYTES: usize = 256;
pub const MAX_STORE_BYTES: usize = 64 * 1024 * 1024;
pub const MAX_FILE_READ_BYTES: u64 = 64 * 1024 * 1024;
pub const MAX_STORAGE_FILES_BYTES: u64 = 256 * 1024 * 1024;
pub const MAX_PLUGIN_STORAGE_BYTES: u64 = 512 * 1024 * 1024;
const TEMP_FILE_PREFIX: &str = ".ardia-tmp-";
static TEMP_SEQ: AtomicU64 = AtomicU64::new(0);

fn unique_temp_path(target: &Path) -> PathBuf {
    let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let pid = std::process::id();
    let name = format!("{TEMP_FILE_PREFIX}{pid}-{seq}");
    target
        .parent()
        .map_or_else(|| PathBuf::from(&name), |parent| parent.join(&name))
}

pub fn storage_dir(data_dir: &Path, id: &str) -> PathBuf {
    data_dir.join(STORAGE_FOLDER).join(id)
}

pub fn wipe_profile_storage(data_dir: &Path, profile_id: &str) -> (usize, bool) {
    if !valid_profile_segment(profile_id) {
        return (0, true);
    }
    let root = data_dir.join(STORAGE_FOLDER);
    let entries = match std::fs::read_dir(&root) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return (0, true),
        Err(_) => return (0, false),
    };
    let mut wiped = 0;
    let mut complete = true;
    for entry in entries {
        let Ok(entry) = entry else {
            complete = false;
            continue;
        };
        let target = entry.path().join(PROFILES_FOLDER).join(profile_id);
        match std::fs::remove_dir_all(&target) {
            Ok(()) => wiped += 1,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(_) => complete = false,
        }
    }
    (wiped, complete)
}

fn profile_key(profile: &str) -> String {
    match OsKind::current() {
        OsKind::Mac | OsKind::Windows => profile.to_ascii_lowercase(),
        OsKind::Linux => profile.to_owned(),
    }
}

fn valid_profile_segment(profile: &str) -> bool {
    !profile.is_empty()
        && profile.len() <= 128
        && profile
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
        && profile != "."
        && profile != ".."
}

fn scope_dir(base: &Path, profile: Option<&str>) -> Result<PathBuf, String> {
    match profile {
        None => Ok(base.to_path_buf()),
        Some(profile) if valid_profile_segment(profile) => {
            Ok(base.join(PROFILES_FOLDER).join(profile))
        }
        Some(_) => Err("profile must be a plain profile id".into()),
    }
}

fn resolve_storage_file(
    base: &Path,
    profile: Option<&str>,
    relative: &str,
) -> Result<PathBuf, String> {
    if relative.is_empty() || relative.len() > 512 || relative.contains('\0') {
        return Err("file path must be a short relative path".into());
    }
    let root = scope_dir(base, profile)?.join(FILES_FOLDER);
    let mut current = root;
    for component in Path::new(relative).components() {
        match component {
            Component::Normal(part) => {
                if part
                    .to_str()
                    .is_some_and(|name| name.starts_with(TEMP_FILE_PREFIX))
                {
                    return Err("file path uses a reserved temporary name".into());
                }
                current.push(part);
            }
            Component::CurDir => {}
            _ => return Err("file path must stay inside plugin storage".into()),
        }
    }
    Ok(current)
}

#[cfg(unix)]
pub(crate) fn set_private_dir(path: &Path) {
    use std::os::unix::fs::PermissionsExt as _;
    let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700));
}

#[cfg(not(unix))]
pub(crate) fn set_private_dir(_path: &Path) {}

#[cfg(unix)]
pub(crate) fn set_private_file(path: &Path) {
    use std::os::unix::fs::PermissionsExt as _;
    let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
}

#[cfg(not(unix))]
pub(crate) fn set_private_file(_path: &Path) {}

fn ensure_private_parent(path: &Path) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        set_private_dir(parent);
    }
    Ok(())
}

fn dir_files_bytes(dir: &Path) -> u64 {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return 0;
    };
    let mut total = 0u64;
    for entry in entries.flatten() {
        let name = entry.file_name();
        if name
            .to_str()
            .is_some_and(|text| text.starts_with(TEMP_FILE_PREFIX))
        {
            continue;
        }
        let path = entry.path();
        let Ok(meta) = std::fs::symlink_metadata(&path) else {
            continue;
        };
        if meta.file_type().is_file() {
            total = total.saturating_add(meta.len());
        } else if meta.file_type().is_dir() {
            total = total.saturating_add(dir_files_bytes(&path));
        }
    }
    total
}

fn check_files_budget(
    files_root: &Path,
    target: &Path,
    incoming_bytes: u64,
    append: bool,
    limit: u64,
) -> Result<(), String> {
    let current = dir_files_bytes(files_root);
    let existing = if append {
        0
    } else {
        std::fs::symlink_metadata(target)
            .ok()
            .filter(|meta| meta.file_type().is_file())
            .map_or(0, |meta| meta.len())
    };
    let next = current
        .saturating_sub(existing)
        .saturating_add(incoming_bytes);
    if next > limit {
        return Err(format!(
            "plugin file storage is limited to {} MB per scope",
            limit / 1024 / 1024
        ));
    }
    Ok(())
}

fn check_plugin_total_budget(
    storage_root: &Path,
    target: &Path,
    incoming_bytes: u64,
    append: bool,
    limit: u64,
) -> Result<(), String> {
    let current = dir_files_bytes(storage_root);
    let existing = if append {
        0
    } else {
        std::fs::symlink_metadata(target)
            .ok()
            .filter(|meta| meta.file_type().is_file())
            .map_or(0, |meta| meta.len())
    };
    let next = current
        .saturating_sub(existing)
        .saturating_add(incoming_bytes);
    if next > limit {
        return Err(format!(
            "plugin total storage is limited to {} MB",
            limit / 1024 / 1024
        ));
    }
    Ok(())
}

pub struct KvStore {
    root: PathBuf,
    path: PathBuf,
    entries: Mutex<Option<BTreeMap<String, Value>>>,
    revoked: AtomicBool,
    budget_lock: Arc<Mutex<()>>,
}

impl KvStore {
    pub fn new(dir: &Path) -> Self {
        Self::with_root(dir.to_path_buf(), dir, Arc::new(Mutex::new(())))
    }

    fn with_root(root: PathBuf, dir: &Path, budget_lock: Arc<Mutex<()>>) -> Self {
        KvStore {
            root,
            path: dir.join(STORAGE_FILE),
            entries: Mutex::new(None),
            revoked: AtomicBool::new(false),
            budget_lock,
        }
    }

    pub fn invalidate(&self) {
        self.revoked.store(true, Ordering::Release);
        *self.entries.lock() = None;
    }

    fn loaded<R>(&self, use_it: impl FnOnce(&mut BTreeMap<String, Value>) -> R) -> R {
        let mut entries = self.entries.lock();
        let entries = entries.get_or_insert_with(|| {
            crate::plugins::folders::read_regular_capped(&self.path, MAX_STORE_BYTES as u64)
                .ok()
                .and_then(|text| serde_json::from_str(&text).ok())
                .unwrap_or_default()
        });
        use_it(entries)
    }

    fn save(&self, entries: &BTreeMap<String, Value>) -> Result<(), String> {
        let bytes = serde_json::to_vec(entries).map_err(|error| error.to_string())?;
        if bytes.len() > MAX_STORE_BYTES {
            return Err(format!(
                "plugin storage is limited to {} MB",
                MAX_STORE_BYTES / 1024 / 1024
            ));
        }
        let _budget = self.budget_lock.lock();
        check_plugin_total_budget(
            &self.root,
            &self.path,
            bytes.len() as u64,
            false,
            MAX_PLUGIN_STORAGE_BYTES,
        )?;
        if let Some(parent) = self.path.parent() {
            std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
            set_private_dir(parent);
        }
        let staged = unique_temp_path(&self.path);
        let written = std::fs::write(&staged, bytes).and_then(|()| {
            set_private_file(&staged);
            std::fs::rename(&staged, &self.path)
        });
        if written.is_err() {
            let _ = std::fs::remove_file(&staged);
        }
        written.map_err(|error| error.to_string())
    }

    pub fn get(&self, key: &str) -> Value {
        if self.revoked.load(Ordering::Acquire) {
            return Value::Null;
        }
        self.loaded(|entries| entries.get(key).cloned().unwrap_or(Value::Null))
    }

    pub fn set(&self, key: &str, value: Value) -> Result<(), String> {
        if key.is_empty() || key.len() > MAX_KEY_BYTES {
            return Err(format!("a storage key is 1 to {MAX_KEY_BYTES} bytes"));
        }
        self.loaded(|entries| {
            if self.revoked.load(Ordering::Acquire) {
                return Err("profile storage was deleted".into());
            }
            let previous = entries.insert(key.to_owned(), value);
            let saved = self.save(entries);
            if saved.is_err() {
                match previous {
                    Some(previous) => entries.insert(key.to_owned(), previous),
                    None => entries.remove(key),
                };
            }
            saved
        })
    }

    pub fn delete(&self, key: &str) -> Result<bool, String> {
        self.loaded(|entries| {
            if self.revoked.load(Ordering::Acquire) {
                return Ok(false);
            }
            let removed = entries.remove(key).is_some();
            if removed {
                self.save(entries)?;
            }
            Ok(removed)
        })
    }

    pub fn keys(&self) -> Vec<String> {
        if self.revoked.load(Ordering::Acquire) {
            return Vec::new();
        }
        self.loaded(|entries| entries.keys().cloned().collect())
    }

    pub fn clear(&self) -> Result<(), String> {
        self.loaded(|entries| {
            if self.revoked.load(Ordering::Acquire) {
                return Ok(());
            }
            entries.clear();
            self.save(entries)
        })
    }
}

#[derive(Default)]
pub struct ProfileStoreGate {
    revoked_profiles: Mutex<HashSet<String>>,
    profile_locks: Mutex<HashMap<String, Weak<Mutex<()>>>>,
}

impl ProfileStoreGate {
    pub fn lock_for(&self, profile: &str) -> Arc<Mutex<()>> {
        let key = profile_key(profile);
        let mut locks = self.profile_locks.lock();
        if let Some(existing) = locks.get(&key).and_then(Weak::upgrade) {
            return existing;
        }
        if locks.len() >= 64 {
            locks.retain(|_, weak| weak.strong_count() > 0);
        }
        let created = Arc::new(Mutex::new(()));
        locks.insert(key, Arc::downgrade(&created));
        created
    }

    pub fn is_revoked(&self, profile: &str) -> bool {
        self.revoked_profiles.lock().contains(&profile_key(profile))
    }

    pub fn revoke_with(&self, profile: &str, invalidate: impl FnOnce()) {
        if !valid_profile_segment(profile) {
            return;
        }
        let lock = self.lock_for(profile);
        let _guard = lock.lock();
        self.revoked_profiles.lock().insert(profile_key(profile));
        invalidate();
    }
}

pub struct ScopedStores {
    base: PathBuf,
    stores: Mutex<HashMap<Option<String>, Arc<KvStore>>>,
    gate: Arc<ProfileStoreGate>,
    global_lock: Mutex<()>,
    budget_lock: Arc<Mutex<()>>,
}

impl ScopedStores {
    pub fn new(base: PathBuf) -> Self {
        Self::with_gate(base, Arc::new(ProfileStoreGate::default()))
    }

    pub fn with_gate(base: PathBuf, gate: Arc<ProfileStoreGate>) -> Self {
        Self {
            base,
            stores: Mutex::new(HashMap::new()),
            gate,
            global_lock: Mutex::new(()),
            budget_lock: Arc::new(Mutex::new(())),
        }
    }

    pub fn drop_profile(&self, profile: &str) {
        self.gate.revoke_with(profile, || {
            self.invalidate_profile_locked(profile);
        });
    }

    pub fn invalidate_profile_locked(&self, profile: &str) {
        let removed = self.stores.lock().remove(&Some(profile_key(profile)));
        if let Some(store) = removed {
            store.invalidate();
        }
    }

    fn with_profile_lock<T>(
        &self,
        profile: Option<&str>,
        run: impl FnOnce() -> Result<T, String>,
    ) -> Result<T, String> {
        if let Some(profile) = profile {
            if !valid_profile_segment(profile) {
                return Err("profile must be a plain profile id".into());
            }
            let lock = self.gate.lock_for(profile);
            let _guard = lock.lock();
            if self.gate.is_revoked(profile) {
                return Err("that profile was deleted".into());
            }
            run()
        } else {
            let _guard = self.global_lock.lock();
            run()
        }
    }

    fn store_locked(&self, profile: Option<&str>) -> Result<Arc<KvStore>, String> {
        let dir = scope_dir(&self.base, profile)?;
        let key = profile.map(profile_key);
        let mut stores = self.stores.lock();
        Ok(Arc::clone(stores.entry(key).or_insert_with(|| {
            Arc::new(KvStore::with_root(
                self.base.clone(),
                &dir,
                Arc::clone(&self.budget_lock),
            ))
        })))
    }

    fn with_store<T>(
        &self,
        profile: Option<&str>,
        run: impl FnOnce(&KvStore) -> Result<T, String>,
    ) -> Result<T, String> {
        self.with_profile_lock(profile, || {
            let store = self.store_locked(profile)?;
            run(&store)
        })
    }

    #[cfg(test)]
    fn store(&self, profile: Option<&str>) -> Result<Arc<KvStore>, String> {
        self.with_profile_lock(profile, || self.store_locked(profile))
    }
}

fn profile_option(args: &[Value], index: usize) -> Result<Option<String>, String> {
    match options_arg(args, index).get("profile") {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(value)) if valid_profile_segment(value) => Ok(Some(value.clone())),
        Some(_) => Err("profile must be a plain profile id".into()),
    }
}

fn checked_profile_option(
    ctx: &PluginCtx,
    args: &[Value],
    index: usize,
) -> Result<Option<String>, String> {
    let Some(profile) = profile_option(args, index)? else {
        return Ok(None);
    };
    if ardia_state::ProfileId::new(&profile).is_incognito() {
        return Err("incognito profiles don't have persistent storage".into());
    }
    let state = ctx.env.state().ok_or(STOPPED)?;
    if state.profile(&profile).is_none() {
        return Err(format!("there's no profile {profile}"));
    }
    Ok(Some(profile))
}

pub fn module(ctx: &Arc<PluginCtx>) -> HostModule {
    let stores = Arc::clone(&ctx.stores);
    let get_stores = Arc::clone(&stores);
    let get_ctx = Arc::clone(ctx);
    let set_stores = Arc::clone(&stores);
    let set_ctx = Arc::clone(ctx);
    let delete_stores = Arc::clone(&stores);
    let delete_ctx = Arc::clone(ctx);
    let keys_stores = Arc::clone(&stores);
    let keys_ctx = Arc::clone(ctx);
    let clear_stores = Arc::clone(&stores);
    let clear_ctx = Arc::clone(ctx);
    let read_file_ctx = Arc::clone(ctx);
    let write_file_ctx = Arc::clone(ctx);
    let append_ctx = Arc::clone(ctx);
    let list_files_ctx = Arc::clone(ctx);
    let remove_file_ctx = Arc::clone(ctx);
    let path_ctx = Arc::clone(ctx);
    HostModule::new("ardia/storage")
        .doc("Persistent key-value and private per-profile file storage for this plugin.")
        .async_fn(
            "get",
            Signature::new()
                .param("key", "string")
                .opt_param("options", "{ profile?: string }")
                .returns("unknown"),
            move |args, responder| {
                let stores = Arc::clone(&get_stores);
                get_ctx.io(responder, move |ctx| {
                    let key = text_arg(&args, 0, "key")?;
                    let profile = checked_profile_option(ctx, &args, 1)?;
                    stores.with_store(profile.as_deref(), |store| Ok(store.get(&key)))
                });
            },
        )
        .async_fn(
            "set",
            Signature::new()
                .param("key", "string")
                .param("value", "unknown")
                .opt_param("options", "{ profile?: string }")
                .returns("void"),
            move |args, responder| {
                let stores = Arc::clone(&set_stores);
                set_ctx.io(responder, move |ctx| {
                    let key = text_arg(&args, 0, "key")?;
                    let profile = checked_profile_option(ctx, &args, 2)?;
                    let value = args.get(1).cloned().unwrap_or(Value::Null);
                    stores.with_store(profile.as_deref(), |store| {
                        store.set(&key, value)?;
                        Ok(Value::Null)
                    })
                });
            },
        )
        .async_fn(
            "remove",
            Signature::new()
                .param("key", "string")
                .opt_param("options", "{ profile?: string }")
                .returns("boolean"),
            move |args, responder| {
                let stores = Arc::clone(&delete_stores);
                delete_ctx.io(responder, move |ctx| {
                    let key = text_arg(&args, 0, "key")?;
                    let profile = checked_profile_option(ctx, &args, 1)?;
                    stores.with_store(profile.as_deref(), |store| {
                        Ok(Value::Bool(store.delete(&key)?))
                    })
                });
            },
        )
        .async_fn(
            "keys",
            Signature::new()
                .opt_param("options", "{ profile?: string }")
                .returns("string[]"),
            move |args, responder| {
                let stores = Arc::clone(&keys_stores);
                keys_ctx.io(responder, move |ctx| {
                    let profile = checked_profile_option(ctx, &args, 0)?;
                    stores.with_store(profile.as_deref(), |store| {
                        Ok(Value::Array(
                            store.keys().into_iter().map(Value::String).collect(),
                        ))
                    })
                });
            },
        )
        .async_fn(
            "clear",
            Signature::new()
                .opt_param("options", "{ profile?: string }")
                .returns("void"),
            move |args, responder| {
                let stores = Arc::clone(&clear_stores);
                clear_ctx.io(responder, move |ctx| {
                    let profile = checked_profile_option(ctx, &args, 0)?;
                    stores.with_store(profile.as_deref(), |store| {
                        store.clear().map(|()| Value::Null)
                    })
                });
            },
        )
        .async_fn(
            "readFile",
            Signature::new()
                .param("name", "string")
                .opt_param("options", "{ profile?: string }")
                .returns("string | null"),
            move |args, responder| {
                read_file_ctx.io(responder, move |ctx| {
                    let name = text_arg(&args, 0, "name")?;
                    let profile = checked_profile_option(ctx, &args, 1)?;
                    ctx.stores.with_profile_lock(profile.as_deref(), || {
                        let path =
                            resolve_storage_file(&ctx.storage_dir, profile.as_deref(), &name)?;
                        match crate::plugins::folders::read_regular_capped(
                            &path,
                            MAX_FILE_READ_BYTES,
                        ) {
                            Ok(text) => Ok(Value::String(text)),
                            Err(crate::plugins::folders::ReadProblem::Missing) => Ok(Value::Null),
                            Err(crate::plugins::folders::ReadProblem::TooLarge) => {
                                Err("file exceeds read cap".to_owned())
                            }
                            Err(crate::plugins::folders::ReadProblem::Unreadable) => {
                                Err("file could not be read".to_owned())
                            }
                        }
                    })
                });
            },
        )
        .async_fn(
            "writeFile",
            Signature::new()
                .param("name", "string")
                .param("text", "string")
                .opt_param("options", "{ profile?: string }")
                .returns("void"),
            move |args, responder| {
                write_file_ctx.io(responder, move |ctx| {
                    let name = text_arg(&args, 0, "name")?;
                    let text = text_arg(&args, 1, "text")?;
                    let profile = checked_profile_option(ctx, &args, 2)?;
                    ctx.stores.with_profile_lock(profile.as_deref(), || {
                        let files_root =
                            scope_dir(&ctx.storage_dir, profile.as_deref())?.join(FILES_FOLDER);
                        let path =
                            resolve_storage_file(&ctx.storage_dir, profile.as_deref(), &name)?;
                        let _budget = ctx.stores.budget_lock.lock();
                        check_files_budget(
                            &files_root,
                            &path,
                            text.len() as u64,
                            false,
                            MAX_STORAGE_FILES_BYTES,
                        )?;
                        check_plugin_total_budget(
                            &ctx.storage_dir,
                            &path,
                            text.len() as u64,
                            false,
                            MAX_PLUGIN_STORAGE_BYTES,
                        )?;
                        ensure_private_parent(&path)?;
                        let staged = unique_temp_path(&path);
                        let written = std::fs::write(&staged, text.as_bytes()).and_then(|()| {
                            set_private_file(&staged);
                            std::fs::rename(&staged, &path)
                        });
                        if written.is_err() {
                            let _ = std::fs::remove_file(&staged);
                        }
                        written.map_err(|error| error.to_string())?;
                        Ok(Value::Null)
                    })
                });
            },
        )
        .async_fn(
            "append",
            Signature::new()
                .param("name", "string")
                .param("text", "string")
                .opt_param("options", "{ profile?: string }")
                .returns("void"),
            move |args, responder| {
                append_ctx.io(responder, move |ctx| {
                    let name = text_arg(&args, 0, "name")?;
                    let text = text_arg(&args, 1, "text")?;
                    let profile = checked_profile_option(ctx, &args, 2)?;
                    ctx.stores.with_profile_lock(profile.as_deref(), || {
                        let files_root =
                            scope_dir(&ctx.storage_dir, profile.as_deref())?.join(FILES_FOLDER);
                        let path =
                            resolve_storage_file(&ctx.storage_dir, profile.as_deref(), &name)?;
                        let _budget = ctx.stores.budget_lock.lock();
                        check_files_budget(
                            &files_root,
                            &path,
                            text.len() as u64,
                            true,
                            MAX_STORAGE_FILES_BYTES,
                        )?;
                        check_plugin_total_budget(
                            &ctx.storage_dir,
                            &path,
                            text.len() as u64,
                            true,
                            MAX_PLUGIN_STORAGE_BYTES,
                        )?;
                        ensure_private_parent(&path)?;
                        let mut file = std::fs::OpenOptions::new()
                            .create(true)
                            .append(true)
                            .open(&path)
                            .map_err(|error| error.to_string())?;
                        set_private_file(&path);
                        file.write_all(text.as_bytes())
                            .map_err(|error| error.to_string())?;
                        Ok(Value::Null)
                    })
                });
            },
        )
        .async_fn(
            "listFiles",
            Signature::new()
                .opt_param("options", "{ profile?: string }")
                .returns("string[]"),
            move |args, responder| {
                list_files_ctx.io(responder, move |ctx| {
                    let profile = checked_profile_option(ctx, &args, 0)?;
                    ctx.stores.with_profile_lock(profile.as_deref(), || {
                        let dir =
                            scope_dir(&ctx.storage_dir, profile.as_deref())?.join(FILES_FOLDER);
                        if !dir.is_dir() {
                            return Ok(Value::Array(Vec::new()));
                        }
                        let mut names = Vec::new();
                        for entry in std::fs::read_dir(&dir)
                            .map_err(|error| error.to_string())?
                            .flatten()
                        {
                            let name = entry.file_name().to_string_lossy().into_owned();
                            if !name.starts_with(TEMP_FILE_PREFIX) {
                                names.push(name);
                            }
                        }
                        names.sort();
                        Ok(Value::Array(names.into_iter().map(Value::String).collect()))
                    })
                });
            },
        )
        .async_fn(
            "removeFile",
            Signature::new()
                .param("name", "string")
                .opt_param("options", "{ profile?: string }")
                .returns("boolean"),
            move |args, responder| {
                remove_file_ctx.io(responder, move |ctx| {
                    let name = text_arg(&args, 0, "name")?;
                    let profile = checked_profile_option(ctx, &args, 1)?;
                    ctx.stores.with_profile_lock(profile.as_deref(), || {
                        let path =
                            resolve_storage_file(&ctx.storage_dir, profile.as_deref(), &name)?;
                        match std::fs::remove_file(&path) {
                            Ok(()) => Ok(Value::Bool(true)),
                            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                                Ok(Value::Bool(false))
                            }
                            Err(error) => Err(error.to_string()),
                        }
                    })
                });
            },
        )
        .sync_fn(
            "path",
            Signature::new()
                .opt_param("options", "{ profile?: string }")
                .returns("string"),
            move |args| {
                let profile = checked_profile_option(&path_ctx, &args, 0)?;
                path_ctx.stores.with_profile_lock(profile.as_deref(), || {
                    let dir = scope_dir(&path_ctx.storage_dir, profile.as_deref())?;
                    Ok(json!(dir.to_string_lossy()))
                })
            },
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_persist_across_stores_and_bad_keys_are_refused() {
        let dir = tempfile::tempdir().unwrap();
        let store = KvStore::new(dir.path());
        assert_eq!(store.get("missing"), Value::Null);
        store
            .set("command", serde_json::json!(["mock", "--json"]))
            .unwrap();
        store.set("n", serde_json::json!(3)).unwrap();
        assert!(store.set("", Value::Null).is_err());
        assert!(
            store
                .set(&"k".repeat(MAX_KEY_BYTES + 1), Value::Null)
                .is_err()
        );
        let again = KvStore::new(dir.path());
        assert_eq!(again.get("command"), serde_json::json!(["mock", "--json"]));
        assert_eq!(again.keys(), vec!["command".to_owned(), "n".to_owned()]);
        assert!(again.delete("n").unwrap());
        assert!(!again.delete("n").unwrap());
        again.clear().unwrap();
        assert!(KvStore::new(dir.path()).keys().is_empty());
    }

    #[test]
    fn a_write_over_the_cap_is_refused_and_rolled_back() {
        let dir = tempfile::tempdir().unwrap();
        let store = KvStore::new(dir.path());
        store.set("small", Value::Bool(true)).unwrap();
        let huge = Value::String("x".repeat(MAX_STORE_BYTES));
        assert!(store.set("huge", huge).is_err());
        assert_eq!(store.get("huge"), Value::Null);
        assert_eq!(KvStore::new(dir.path()).keys(), vec!["small".to_owned()]);
    }

    #[test]
    fn wiping_a_profile_removes_every_plugins_profile_storage_folder() {
        let dir = tempfile::tempdir().unwrap();
        let p1 = storage_dir(dir.path(), "alpha")
            .join(PROFILES_FOLDER)
            .join("work");
        let p2 = storage_dir(dir.path(), "beta")
            .join(PROFILES_FOLDER)
            .join("work");
        let kept = storage_dir(dir.path(), "alpha")
            .join(PROFILES_FOLDER)
            .join("personal");
        for path in [&p1, &p2, &kept] {
            std::fs::create_dir_all(path).unwrap();
            std::fs::write(path.join("kv.json"), "{}").unwrap();
        }
        assert_eq!(wipe_profile_storage(dir.path(), "work"), (2, true));
        assert!(!p1.exists() && !p2.exists());
        assert!(kept.exists());
        assert_eq!(wipe_profile_storage(dir.path(), "../escape"), (0, true));
    }

    #[test]
    fn drop_profile_invalidates_loaded_store_and_temp_paths_never_collide() {
        let dir = tempfile::tempdir().unwrap();
        let gate = Arc::new(ProfileStoreGate::default());
        let stores = ScopedStores::with_gate(dir.path().to_path_buf(), Arc::clone(&gate));
        let store = stores.store(Some("work")).unwrap();
        store.set("secret", json!("value")).unwrap();
        assert_eq!(store.get("secret"), json!("value"));
        stores.drop_profile("work");
        assert_eq!(store.get("secret"), Value::Null);
        assert!(store.set("resurrect", json!("nope")).is_err());
        assert!(stores.store(Some("work")).is_err());
        assert!(stores.with_profile_lock(Some("work"), || Ok(())).is_err());

        let reloaded = ScopedStores::with_gate(dir.path().to_path_buf(), Arc::clone(&gate));
        assert!(reloaded.store(Some("work")).is_err());
        assert_eq!(
            reloaded.store(Some("Work")).is_err(),
            !OsKind::current().is_linux()
        );

        assert!(
            reloaded
                .with_profile_lock(Some("../escape"), || Ok(()))
                .is_err()
        );
        assert!(profile_option(&[json!({ "profile": "" })], 0).is_err());
        assert!(profile_option(&[json!({ "profile": 42 })], 0).is_err());
        assert_eq!(profile_option(&[json!({})], 0).unwrap(), None);
        assert_eq!(
            profile_option(&[json!({ "profile": "work" })], 0).unwrap(),
            Some("work".into())
        );

        let report_tmp = resolve_storage_file(dir.path(), None, "report.tmp").unwrap();
        let report_json = resolve_storage_file(dir.path(), None, "report.json").unwrap();
        let temp_a = unique_temp_path(&report_json);
        let temp_b = unique_temp_path(&report_json);
        assert_ne!(temp_a, report_tmp);
        assert_ne!(temp_a, temp_b);
        assert!(resolve_storage_file(dir.path(), None, ".ardia-tmp-1-0").is_err());

        let files_root = dir.path().join(FILES_FOLDER);
        std::fs::create_dir_all(&files_root).unwrap();
        let log_file = files_root.join("log.txt");
        std::fs::write(&log_file, vec![b'a'; 600]).unwrap();
        assert!(check_files_budget(&files_root, &log_file, 400, true, 1024).is_ok());
        assert!(check_files_budget(&files_root, &log_file, 500, true, 1024).is_err());
        assert!(check_files_budget(&files_root, &log_file, 900, false, 1024).is_ok());
        assert!(check_files_budget(&files_root, &log_file, 1100, false, 1024).is_err());

        let other_scope_file = dir
            .path()
            .join(PROFILES_FOLDER)
            .join("work")
            .join(FILES_FOLDER)
            .join("extra.txt");
        assert!(check_plugin_total_budget(dir.path(), &other_scope_file, 400, false, 1024).is_ok());
        assert!(
            check_plugin_total_budget(dir.path(), &other_scope_file, 500, false, 1024).is_err()
        );
        assert!(check_plugin_total_budget(dir.path(), &log_file, 900, false, 1024).is_ok());
    }
}
