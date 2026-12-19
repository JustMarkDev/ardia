#[cfg(unix)]
use crate::platform::context_menu_share as platform;

#[cfg(unix)]
#[path = "context_menu_share/unix.rs"]
mod staging;
#[cfg(not(unix))]
#[path = "context_menu_share/non_unix.rs"]
mod staging;

use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::{Duration, SystemTime};

use ardia_engine::EngineTabId;
use serde_json::Value;

use crate::coordinator::AppCoordinator;

pub use staging::staged_image;
use staging::{copy_staged, private_dir};

pub const KEPT_SHARES: usize = 10;
pub const SHARED_IMAGE_LIFETIME: Duration = Duration::from_secs(3600);
pub const LARGEST_SHARED_IMAGE: usize = 32 * 1024 * 1024;
pub const STAGING_PREFIX: &str = "Ardia Share Staging ";
const ROOT_NAME: &str = "Ardia Shared Images";

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Shared {
    Url {
        url: String,
        title: Option<String>,
    },
    Text(String),
    Image {
        file: PathBuf,
        mime: String,
        source: Option<String>,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub struct SharePlan {
    pub shared: Shared,
    pub point: Option<(f64, f64)>,
}

fn text_of<'a>(share: &'a Value, key: &str) -> Option<&'a str> {
    share.get(key).and_then(Value::as_str)
}

fn web_url(url: Option<&str>) -> Option<String> {
    let url = url?;
    let lower = url.get(..8).unwrap_or(url).to_ascii_lowercase();
    (lower.starts_with("https://") || lower.starts_with("http://"))
        .then(|| ardia_state::omnibox::url::clean_url(url))
}

pub fn clean_link_title(title: Option<&str>, url: &str) -> Option<String> {
    let one_line = title?
        .split(['\r', '\n', '\u{2028}', '\u{2029}'])
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    if one_line.is_empty() {
        return None;
    }
    Some(if one_line == url.trim() {
        ardia_state::omnibox::url::clean_url(url)
    } else {
        ardia_state::omnibox::url::clean_url(&one_line)
    })
}

pub fn plan(share: &Value, page_url: &str, page_title: &str) -> Option<SharePlan> {
    let point = share
        .get("point")
        .and_then(Value::as_array)
        .filter(|point| point.len() == 2)
        .and_then(|point| Some((point[0].as_f64()?, point[1].as_f64()?)))
        .filter(|(x, y)| x.is_finite() && y.is_finite());
    let link = |raw: Option<&str>| {
        let url = web_url(raw)?;
        let title = clean_link_title(text_of(share, "title"), raw.unwrap_or_default());
        Some(Shared::Url { url, title })
    };
    let shared = match text_of(share, "kind")? {
        "page" => Shared::Url {
            url: web_url(Some(page_url))?,
            title: clean_link_title(Some(page_title), page_url),
        },
        "text" => Shared::Text(
            text_of(share, "text")
                .filter(|text| !text.is_empty())?
                .to_owned(),
        ),
        "image" => match staged_image(text_of(share, "imageFile")) {
            Some(file) => Shared::Image {
                file,
                mime: text_of(share, "mimeType").unwrap_or_default().to_owned(),
                source: web_url(text_of(share, "url")),
            },
            None => link(text_of(share, "url"))?,
        },
        "link" | "video" | "audio" => link(text_of(share, "url"))?,
        _ => return None,
    };
    Some(SharePlan { shared, point })
}

fn extension(mime: &str) -> &'static str {
    match mime.to_ascii_lowercase().as_str() {
        "image/png" => "png",
        "image/gif" => "gif",
        "image/webp" => "webp",
        _ => "jpg",
    }
}

pub fn image_name(source: Option<&str>, mime: &str) -> String {
    let stem = file_stem(source).unwrap_or_else(|| "Image".to_owned());
    format!("{stem}.{}", extension(mime))
}

pub use ardia_webkit::context_menu::file_stem;

pub(crate) fn share_folders(own: &Path) -> Vec<(SystemTime, PathBuf)> {
    let Ok(entries) = std::fs::read_dir(own) else {
        return Vec::new();
    };
    let mut folders: Vec<(SystemTime, PathBuf)> = entries
        .flatten()
        .filter(|entry| {
            entry
                .file_name()
                .to_str()
                .is_some_and(|name| uuid::Uuid::parse_str(name).is_ok())
        })
        .filter_map(|entry| {
            let meta = std::fs::symlink_metadata(entry.path()).ok()?;
            meta.is_dir().then(|| {
                (
                    meta.modified().unwrap_or(SystemTime::UNIX_EPOCH),
                    entry.path(),
                )
            })
        })
        .collect();
    folders.sort();
    folders
}

fn remove_share_folder(folder: &Path) {
    if let Ok(entries) = std::fs::read_dir(folder) {
        for entry in entries.flatten() {
            if std::fs::symlink_metadata(entry.path()).is_ok_and(|meta| meta.is_file()) {
                let _ = std::fs::remove_file(entry.path());
            }
        }
    }
    let _ = std::fs::remove_dir(folder);
}

pub fn prune(own: &Path, kept: usize, now: SystemTime) {
    let folders = share_folders(own);
    let extra = folders.len().saturating_sub(kept);
    for (index, (made, folder)) in folders.iter().enumerate() {
        let stale = now
            .duration_since(*made)
            .is_ok_and(|age| age >= SHARED_IMAGE_LIFETIME);
        if index < extra || stale {
            remove_share_folder(folder);
        }
    }
}

pub fn next_expiry(own: &Path, now: SystemTime) -> Option<Duration> {
    share_folders(own).first().map(|(made, _)| {
        (*made + SHARED_IMAGE_LIFETIME)
            .duration_since(now)
            .unwrap_or_default()
    })
}

pub fn save_image(own: &Path, staged: &Path, mime: &str, source: Option<&str>) -> Option<PathBuf> {
    let saved = move_into(own, staged, mime, source);
    let _ = std::fs::remove_file(staged);
    saved
}

fn move_into(own: &Path, staged: &Path, mime: &str, source: Option<&str>) -> Option<PathBuf> {
    if !private_dir(own) {
        return None;
    }
    prune(own, KEPT_SHARES.saturating_sub(1), SystemTime::now());
    let folder = own.join(uuid::Uuid::new_v4().to_string());
    if !private_dir(&folder) {
        return None;
    }
    let file = folder.join(image_name(source, mime));
    if !copy_staged(staged, &file, LARGEST_SHARED_IMAGE as u64) {
        remove_share_folder(&folder);
        return None;
    }
    Some(file)
}

fn remove_shared_file(file: &Path) {
    if let Some(folder) = file.parent() {
        remove_share_folder(folder);
    }
}

static SWEEPING: parking_lot::Mutex<bool> = parking_lot::Mutex::new(false);

fn sweep_when_due(own: &'static Path) {
    let mut sweeping = SWEEPING.lock();
    if *sweeping {
        return;
    }
    *sweeping = true;
    drop(sweeping);
    let spawned = std::thread::Builder::new()
        .name("ardia-share-expiry".into())
        .spawn(move || {
            loop {
                let due = {
                    let mut sweeping = SWEEPING.lock();
                    let due = next_expiry(own, SystemTime::now());
                    if due.is_none() {
                        *sweeping = false;
                    }
                    due
                };
                let Some(due) = due else {
                    return;
                };
                std::thread::sleep(due + Duration::from_millis(50));
                prune(own, KEPT_SHARES, SystemTime::now());
            }
        });
    if spawned.is_err() {
        *SWEEPING.lock() = false;
    }
}

pub(crate) fn own_folder() -> Option<&'static Path> {
    static OWN: OnceLock<Option<PathBuf>> = OnceLock::new();
    OWN.get_or_init(|| {
        let base = std::env::var_os(crate::cli::DATA_DIR_ENV)
            .filter(|dir| !dir.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(std::env::temp_dir);
        let root = base.join(ROOT_NAME);
        if !private_dir(&root) {
            return None;
        }
        remove_stale_owners(&root, SystemTime::now());
        Some(root.join(format!("{}-{}", std::process::id(), uuid::Uuid::new_v4())))
    })
    .as_deref()
}

pub fn remove_stale_owners(root: &Path, now: SystemTime) {
    let Ok(entries) = std::fs::read_dir(root) else {
        return;
    };
    for entry in entries.flatten() {
        let owner = entry
            .file_name()
            .to_str()
            .and_then(|name| name.split_once('-'))
            .is_some_and(|(pid, id)| {
                pid.parse::<u32>().is_ok() && uuid::Uuid::parse_str(id).is_ok()
            });
        let stale = std::fs::symlink_metadata(entry.path()).is_ok_and(|meta| {
            meta.is_dir()
                && meta.modified().is_ok_and(|made| {
                    now.duration_since(made)
                        .is_ok_and(|age| age >= SHARED_IMAGE_LIFETIME)
                })
        });
        if owner && stale {
            prune(&entry.path(), 0, now);
            let _ = std::fs::remove_dir(entry.path());
        }
    }
}

impl AppCoordinator {
    pub(crate) fn share_from_context_menu(&self, engine_tab: EngineTabId, share: &Value) {
        let Some(tab) = self.state_tab(engine_tab) else {
            return;
        };
        self.share_from_tab_menu(&tab, share);
    }

    pub(crate) fn share_from_tab_menu(&self, tab: &ardia_state::TabId, share: &Value) {
        let tab = tab.clone();
        let state = self.store().snapshot();
        let Some(listed) = state.tab(tab.as_str()) else {
            return;
        };
        let page_title = listed
            .custom_title
            .as_deref()
            .filter(|title| !title.is_empty())
            .unwrap_or(&listed.title);
        let Some(plan) = plan(share, &listed.url, page_title) else {
            if let Some(staged) = staged_image(text_of(share, "imageFile")) {
                let _ = std::fs::remove_file(staged);
            }
            return;
        };
        ardia_telemetry::counts::count("context_menu_shares");
        let (item, file) = match plan.shared {
            Shared::Image { file, mime, source } => {
                let saved = match own_folder() {
                    Some(own) => {
                        let saved = save_image(own, &file, &mime, source.as_deref());
                        if saved.is_some() {
                            sweep_when_due(own);
                        }
                        saved
                    }
                    None => {
                        let _ = std::fs::remove_file(&file);
                        None
                    }
                };
                match (saved, source) {
                    (Some(saved), _) => match url::Url::from_file_path(&saved) {
                        Ok(url) => (
                            Shared::Url {
                                url: url.into(),
                                title: None,
                            },
                            Some(saved),
                        ),
                        Err(()) => {
                            remove_shared_file(&saved);
                            ardia_telemetry::counts::count("context_menu_shares_failed");
                            return;
                        }
                    },
                    (None, Some(url)) => (Shared::Url { url, title: None }, None),
                    (None, None) => {
                        ardia_telemetry::counts::count("context_menu_shares_failed");
                        return;
                    }
                }
            }
            other => (other, None),
        };
        if !self.show_share_picker(&tab, item, plan.point, file.as_deref()) {
            if let Some(file) = &file {
                remove_shared_file(file);
            }
            ardia_telemetry::counts::count("context_menu_shares_failed");
        }
    }
}
