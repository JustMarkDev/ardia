use super::*;

fn identity_value(identity: &Identity) -> Value {
    json!({"device": identity.device, "inode": identity.inode})
}

fn base_value(base: &[BaseEntry]) -> Value {
    serde_json::to_value(base).unwrap_or(Value::Array(Vec::new()))
}

pub fn load_folders(data_dir: &Path) -> HashMap<(String, String), Folder> {
    let text = std::fs::read_to_string(data_dir.join(DOC)).unwrap_or_default();
    let doc: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
    if doc
        .get("version")
        .and_then(Value::as_u64)
        .is_some_and(|v| v > DOC_VERSION)
    {
        return HashMap::new();
    }
    let mut out = HashMap::new();
    for (profile, by_key) in doc
        .get("folders")
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
    {
        for (key, f) in by_key.as_object().into_iter().flatten() {
            let Some(path) = f
                .get("path")
                .and_then(Value::as_str)
                .filter(|p| !p.is_empty())
            else {
                continue;
            };
            let Some(base) = f.get("base").and_then(Value::as_array) else {
                continue;
            };
            let identity = f.get("identity").and_then(|i| {
                Some(Identity {
                    device: i.get("device")?.as_i64()?,
                    inode: i.get("inode")?.as_i64()?,
                })
            });
            out.insert(
                (profile.clone(), key.clone()),
                Folder {
                    path: path.to_owned(),
                    base: sf::clean_base(base),
                    added_at: f.get("addedAt").and_then(Value::as_i64).unwrap_or(0),
                    identity,
                },
            );
        }
    }
    out
}

pub fn save_folders(
    data_dir: &Path,
    folders: &HashMap<(String, String), Folder>,
    store: Option<&BrowserStore>,
) -> std::io::Result<()> {
    let mut by_profile: std::collections::BTreeMap<String, Map<String, Value>> =
        std::collections::BTreeMap::new();
    for ((profile, key), f) in folders {
        let mut entry = Map::new();
        entry.insert("path".into(), f.path.clone().into());
        entry.insert("base".into(), base_value(&f.base));
        entry.insert("addedAt".into(), f.added_at.into());
        if let Some(identity) = &f.identity {
            entry.insert("identity".into(), identity_value(identity));
        }
        by_profile
            .entry(profile.clone())
            .or_default()
            .insert(key.clone(), Value::Object(entry));
    }
    let folders: Map<String, Value> = by_profile
        .into_iter()
        .map(|(k, v)| (k, Value::Object(v)))
        .collect();
    let text = json!({"folders": folders, "version": DOC_VERSION}).to_string();
    let temp = data_dir.join(format!(".{DOC}.{}.tmp", uuid::Uuid::new_v4()));
    let target = data_dir.join(DOC);
    let replace = || std::fs::write(&temp, &text).and_then(|_| std::fs::rename(&temp, &target));
    let replaced = match store {
        Some(store) => store.write_fenced(replace),
        None => replace(),
    };
    if replaced.is_err() {
        let _ = std::fs::remove_file(&temp);
    }
    replaced
}

pub(super) fn icloud_drive() -> PathBuf {
    crate::sync_engine::vault::icloud_drive(
        &std::env::var_os("HOME")
            .map(PathBuf::from)
            .unwrap_or_default(),
    )
}

pub fn folder_label(path: &str) -> String {
    let drive = icloud_drive().to_string_lossy().into_owned();
    match path.strip_prefix(&format!("{drive}/")) {
        Some(rest) => std::iter::once("iCloud Drive")
            .chain(rest.split('/'))
            .collect::<Vec<_>>()
            .join(" › "),
        None => path.to_owned(),
    }
}

pub fn status_text(state: &SharedFolderState, path: &str) -> String {
    match state {
        SharedFolderState::Syncing => "Syncing…".to_owned(),
        SharedFolderState::Waiting(1) => "Waiting for 1 link to download".to_owned(),
        SharedFolderState::Waiting(n) => format!("Waiting for {n} links to download"),
        SharedFolderState::Missing => format!(
            "Can’t find the folder in {}",
            folder_label(
                &Path::new(path)
                    .parent()
                    .map(|p| p.to_string_lossy().into_owned())
                    .unwrap_or_default()
            )
        ),
        SharedFolderState::Error(e) => format!("Can’t sync: {e}"),
        SharedFolderState::Paused => "Syncs when this profile is open".to_owned(),
        SharedFolderState::Synced => format!("Synced with {}", folder_label(path)),
    }
}
