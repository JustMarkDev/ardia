use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::{Duration, SystemTime};

use ardia_engine::EngineTabId;
use serde_json::Value;

use crate::coordinator::AppCoordinator;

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

#[cfg(not(unix))]
pub fn staged_image(path: Option<&str>) -> Option<PathBuf> {
    let _ = path;
    None
}

#[cfg(unix)]
pub fn staged_image(path: Option<&str>) -> Option<PathBuf> {
    use std::os::unix::fs::MetadataExt;
    let path = PathBuf::from(path?);
    let parent = path.parent().filter(|_| path.is_absolute())?;
    let staging = format!("{STAGING_PREFIX}{}", std::process::id());
    if parent.file_name()?.to_str()? != staging {
        return None;
    }
    let dir = std::fs::symlink_metadata(parent).ok()?;
    let file = std::fs::symlink_metadata(&path).ok()?;
    let private = |meta: &std::fs::Metadata| meta.mode() & 0o077 == 0 && meta.uid() == dir.uid();
    (dir.is_dir()
        && private(&dir)
        && file.is_file()
        && private(&file)
        && file.len() > 0
        && file.len() <= LARGEST_SHARED_IMAGE as u64)
        .then_some(path)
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

#[cfg(not(unix))]
fn private_dir(path: &Path) -> bool {
    let _ = path;
    false
}

#[cfg(unix)]
fn private_dir(path: &Path) -> bool {
    use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
    if std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(path)
        .is_err()
    {
        return false;
    }
    std::fs::symlink_metadata(path).is_ok_and(|meta| {
        meta.is_dir() && !meta.file_type().is_symlink() && meta.permissions().mode() & 0o077 == 0
    })
}

fn share_folders(own: &Path) -> Vec<(SystemTime, PathBuf)> {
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

#[cfg(not(unix))]
fn copy_staged(staged: &Path, file: &Path, limit: u64) -> bool {
    let _ = (staged, file, limit);
    false
}

#[cfg(unix)]
fn copy_staged(staged: &Path, file: &Path, limit: u64) -> bool {
    use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
    let crate::opened_file::Opened::File(from, meta) =
        crate::opened_file::open(staged, crate::opened_file::Links::Refuse)
    else {
        return false;
    };
    let mine = meta.uid() == unsafe { libc::getuid() } && meta.mode() & 0o077 == 0;
    if !meta.is_file() || !mine || meta.len() == 0 || meta.len() > limit {
        return false;
    }
    if let Some(cloned) = clone_checked(&from, file, limit) {
        return cloned;
    }
    let Ok(mut out) = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(file)
    else {
        return false;
    };
    std::io::copy(
        &mut std::io::Read::take(from, limit.saturating_add(1)),
        &mut out,
    )
    .is_ok_and(|copied| copied > 0 && copied <= limit)
}

#[cfg(target_os = "macos")]
fn clone_checked(from: &std::fs::File, file: &Path, limit: u64) -> Option<bool> {
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::io::AsRawFd;
    let folder = std::fs::File::open(file.parent()?).ok()?;
    let name = std::ffi::CString::new(file.file_name()?.as_bytes()).ok()?;
    let cloned =
        unsafe { libc::fclonefileat(from.as_raw_fd(), folder.as_raw_fd(), name.as_ptr(), 0) };
    if cloned != 0 {
        return None;
    }
    let fits = std::fs::symlink_metadata(file)
        .is_ok_and(|meta| meta.is_file() && meta.len() > 0 && meta.len() <= limit);
    if !fits {
        let _ = std::fs::remove_file(file);
    }
    Some(fits)
}

#[cfg(all(unix, not(target_os = "macos")))]
fn clone_checked(_: &std::fs::File, _: &Path, _: u64) -> Option<bool> {
    None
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

fn own_folder() -> Option<&'static Path> {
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

    #[cfg(target_os = "macos")]
    fn show_share_picker(
        &self,
        tab: &ardia_state::TabId,
        item: Shared,
        point: Option<(f64, f64)>,
        file: Option<&Path>,
    ) -> bool {
        use ardia_engine::macos::dialogs::{ShareItem, share_from_page};
        let anchor = self
            .window_of(tab)
            .and_then(|window| self.engine_window(&window))
            .and_then(|window| self.engine()?.window_host_view(window).ok());
        let Some(anchor) = anchor else {
            return false;
        };
        let items = [match item {
            Shared::Text(text) => ShareItem::Text(text),
            Shared::Url { url, title } => ShareItem::Titled { url, title },
            Shared::Image { .. } => return false,
        }];
        let shown = match point {
            Some((x, y)) => share_from_page(
                &items,
                &anchor,
                ardia_engine::Rect::new(x - 1.0, y - 1.0, 2.0, 2.0),
                true,
                file,
            ),
            None => share_from_page(
                &items,
                &anchor,
                ardia_engine::Rect::new(0.0, 0.0, 1.0, 1.0),
                false,
                file,
            ),
        };
        match shown {
            Ok(()) => true,
            Err(problem) => {
                log::warn!("the share sheet didn't open: {problem}");
                false
            }
        }
    }

    #[cfg(not(target_os = "macos"))]
    fn show_share_picker(
        &self,
        tab: &ardia_state::TabId,
        item: Shared,
        point: Option<(f64, f64)>,
        file: Option<&Path>,
    ) -> bool {
        let _ = (tab, item, point, file);
        false
    }
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::*;
    use serde_json::json;

    fn stage(bytes: &[u8]) -> PathBuf {
        use std::io::Write;
        use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
        let dir = std::env::temp_dir().join(format!("{STAGING_PREFIX}{}", std::process::id()));
        let _ = std::fs::DirBuilder::new().mode(0o700).create(&dir);
        let file = dir.join(uuid::Uuid::new_v4().to_string());
        std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&file)
            .and_then(|mut out| out.write_all(bytes))
            .expect("a staged image");
        file
    }

    #[test]
    fn each_kind_of_page_share_becomes_one_item() {
        let page = "https://news.example/story?utm_source=x";
        let url = |url: &str, title: Option<&str>| Shared::Url {
            url: url.into(),
            title: title.map(str::to_owned),
        };
        assert_eq!(
            plan(
                &json!({ "kind": "page", "point": [10.0, 20.0] }),
                page,
                "A\nStory "
            ),
            Some(SharePlan {
                shared: url("https://news.example/story", Some("A Story")),
                point: Some((10.0, 20.0)),
            })
        );
        assert_eq!(
            plan(&json!({ "kind": "page" }), page, page).map(|p| p.shared),
            Some(url(
                "https://news.example/story",
                Some("https://news.example/story")
            ))
        );
        assert_eq!(
            plan(&json!({ "kind": "page" }), page, "  ").map(|p| p.shared),
            Some(url("https://news.example/story", None))
        );
        assert_eq!(
            plan(&json!({ "kind": "text", "text": "hello" }), page, "").map(|p| p.shared),
            Some(Shared::Text("hello".into()))
        );
        assert_eq!(plan(&json!({ "kind": "text", "text": "" }), page, ""), None);
        assert_eq!(
            plan(
                &json!({ "kind": "link", "url": "https://a.example/x", "title": "A" }),
                page,
                ""
            )
            .map(|p| p.shared),
            Some(url("https://a.example/x", Some("A")))
        );
        assert_eq!(
            plan(
                &json!({ "kind": "link", "url": "javascript:alert(1)" }),
                page,
                ""
            ),
            None
        );
        assert_eq!(
            plan(
                &json!({ "kind": "video", "url": "file:///etc/passwd" }),
                page,
                ""
            ),
            None
        );
        assert_eq!(
            plan(&json!({ "kind": "page" }), "ardia://history", ""),
            None
        );
        let staged = stage(&[1, 2, 3]);
        assert_eq!(
            plan(
                &json!({ "kind": "image", "imageFile": staged, "mimeType": "image/png", "url": "https://cdn.example/cat.png" }),
                page,
                ""
            )
            .map(|p| p.shared),
            Some(Shared::Image {
                file: staged.clone(),
                mime: "image/png".into(),
                source: Some("https://cdn.example/cat.png".into()),
            })
        );
        let _ = std::fs::remove_file(&staged);
        assert_eq!(
            plan(
                &json!({ "kind": "image", "imageFile": "/etc/hosts", "url": "https://cdn.example/cat.png", "title": "Cat" }),
                page,
                ""
            )
            .map(|p| p.shared),
            Some(url("https://cdn.example/cat.png", Some("Cat")))
        );
        assert_eq!(plan(&json!({ "kind": "image" }), page, ""), None);
        assert_eq!(
            plan(&json!({ "kind": "page", "point": ["x", 1] }), page, "").and_then(|p| p.point),
            None
        );
    }

    #[test]
    fn a_share_image_bigger_than_the_event_budget_arrives_as_a_file() {
        let big = vec![7u8; 13 * 1024 * 1024];
        let staged = stage(&big);
        let bus = ardia_engine::events::EventBus::new();
        let events = bus.subscribe();
        let tab = EngineTabId::from_raw(3).expect("a tab");
        bus.publish(ardia_engine::EngineEvent::ShareFromContextMenu {
            tab,
            share: json!({ "kind": "image", "imageFile": staged, "mimeType": "image/png", "url": "https://cdn.example/big.png" }),
        });
        let arrived = events.drain().into_iter().find_map(|event| match event {
            ardia_engine::EngineEvent::ShareFromContextMenu { share, .. } => Some(share),
            _ => None,
        });
        let planned = arrived
            .as_ref()
            .and_then(|share| plan(share, "https://news.example/", ""))
            .map(|p| p.shared);
        let _ = std::fs::remove_file(&staged);
        assert!(
            matches!(&planned, Some(Shared::Image { file, .. }) if *file == staged),
            "{planned:?}"
        );
    }

    #[test]
    fn staged_images_must_be_private_files_in_this_process_staging_folder() {
        use std::os::unix::fs::PermissionsExt;
        let staged = stage(&[1]);
        assert_eq!(
            staged_image(staged.to_str()).as_deref(),
            Some(staged.as_path())
        );
        std::fs::set_permissions(&staged, std::fs::Permissions::from_mode(0o644)).expect("chmod");
        assert_eq!(staged_image(staged.to_str()), None);
        let _ = std::fs::remove_file(&staged);
        let elsewhere = tempfile::tempdir().expect("a scratch dir");
        let other = elsewhere.path().join("Ardia Share Staging 1");
        std::fs::create_dir(&other).expect("dir");
        std::fs::write(other.join("x"), [1]).expect("file");
        assert_eq!(staged_image(other.join("x").to_str()), None);
        assert_eq!(staged_image(Some("relative/x")), None);
        assert_eq!(staged_image(None), None);
    }

    #[test]
    fn hostile_share_payloads_give_no_plan_or_a_web_url() {
        for value in crate::control_ops::tests::shared_hostile_values() {
            for kind in ["page", "text", "link", "image", "video", "audio", "other"] {
                let share = json!({ "kind": kind, "url": value, "text": value, "title": value, "imageFile": value, "mimeType": value, "point": [value, value] });
                if let Some(plan) = plan(&share, "https://ok.example/", "") {
                    match plan.shared {
                        Shared::Url { url, .. } => assert!(url.starts_with("http"), "{url}"),
                        Shared::Text(text) => assert!(!text.is_empty()),
                        Shared::Image { file, .. } => panic!("{file:?} came from a page"),
                    }
                }
            }
        }
    }

    #[test]
    fn shared_images_get_a_safe_name_and_only_the_newest_stay() {
        assert_eq!(
            image_name(
                Some("https://cdn.example/a/My%20Cat.final.png"),
                "image/png"
            ),
            "My Cat.final.png"
        );
        assert_eq!(
            image_name(Some("https://cdn.example/Rock%20&%20Roll.png"), "image/png"),
            "Rock & Roll.png"
        );
        for hostile in [
            "https://cdn.example/..%2F..%2Fetc",
            "https://cdn.example/.hidden.png",
            "https://cdn.example/a%00b%0A.png",
        ] {
            let name = image_name(Some(hostile), "image/webp");
            assert!(
                !name.contains('/')
                    && !name.starts_with('.')
                    && !name.chars().any(char::is_control),
                "{name}"
            );
        }
        assert_eq!(image_name(None, "image/heic"), "Image.jpg");
        assert_eq!(
            image_name(Some("https://cdn.example/"), "image/gif"),
            "Image.gif"
        );
        let root = tempfile::tempdir().expect("a scratch dir");
        let own = root.path().join("own");
        let mut saved = Vec::new();
        for n in 0..(KEPT_SHARES + 3) {
            let staged = stage(&[n as u8]);
            let file = save_image(&own, &staged, "image/png", Some("https://x.example/p.png"))
                .expect("a saved image");
            assert!(!staged.exists(), "the staged copy is gone");
            assert_eq!(std::fs::read(&file).expect("the image"), vec![n as u8]);
            saved.push(file);
        }
        let left = share_folders(&own).len();
        assert_eq!(left, KEPT_SHARES);
        assert!(saved.last().is_some_and(|file| file.exists()));
        assert!(!saved[0].exists());
        prune(
            &own,
            KEPT_SHARES,
            SystemTime::now() + SHARED_IMAGE_LIFETIME + Duration::from_secs(1),
        );
        assert_eq!(share_folders(&own).len(), 0);
        let other = root.path().join(format!("1-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&other).expect("another owner");
        let keep = root.path().join("not-an-owner");
        std::fs::create_dir(&keep).expect("a stranger");
        remove_stale_owners(root.path(), SystemTime::now());
        assert!(other.exists());
        remove_stale_owners(
            root.path(),
            SystemTime::now() + SHARED_IMAGE_LIFETIME + Duration::from_secs(1),
        );
        assert!(!other.exists());
        assert!(keep.exists());
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_staged_image_is_cloned_from_the_checked_file_not_copied() {
        let root = tempfile::tempdir().expect("a scratch dir");
        let staged = stage(&[7; 4096]);
        let from = std::fs::File::open(&staged).unwrap();
        let file = root.path().join("shared.png");
        assert_eq!(clone_checked(&from, &file, 1 << 20), Some(true));
        assert_eq!(std::fs::read(&file).unwrap(), vec![7; 4096]);
        let too_small = root.path().join("over.png");
        assert_eq!(clone_checked(&from, &too_small, 16), Some(false));
        assert!(!too_small.exists(), "a clone past the limit is removed");
        let _ = std::fs::remove_file(&staged);
    }

    #[test]
    fn a_staged_image_that_changed_after_it_was_checked_is_never_shared() {
        use std::os::unix::fs::PermissionsExt;
        let root = tempfile::tempdir().expect("a scratch dir");
        let own = root.path().join("own");
        let opened_up = stage(&[1, 2, 3]);
        std::fs::set_permissions(&opened_up, std::fs::Permissions::from_mode(0o644)).unwrap();
        assert_eq!(save_image(&own, &opened_up, "image/png", None), None);
        let emptied = stage(&[1, 2, 3]);
        std::fs::write(&emptied, b"").unwrap();
        assert_eq!(save_image(&own, &emptied, "image/png", None), None);
        let linked = stage(&[1, 2, 3]);
        std::fs::remove_file(&linked).unwrap();
        std::os::unix::fs::symlink(root.path(), &linked).unwrap();
        assert_eq!(save_image(&own, &linked, "image/png", None), None);
        let _ = std::fs::remove_file(&linked);
        assert!(
            share_folders(&own).is_empty(),
            "no share folder is left behind"
        );
    }

    #[test]
    fn a_lone_shared_image_is_due_to_expire_after_its_lifetime() {
        let root = tempfile::tempdir().expect("a scratch dir");
        let own = root.path().join("own");
        assert_eq!(next_expiry(&own, SystemTime::now()), None);
        let file = save_image(&own, &stage(&[1]), "image/png", None).expect("saved");
        let due = next_expiry(&own, SystemTime::now()).expect("due");
        assert!(
            due <= SHARED_IMAGE_LIFETIME && due > SHARED_IMAGE_LIFETIME - Duration::from_secs(60)
        );
        prune(
            &own,
            KEPT_SHARES,
            SystemTime::now() + due + Duration::from_secs(1),
        );
        assert!(!file.exists());
        assert_eq!(next_expiry(&own, SystemTime::now()), None);
    }

    #[test]
    fn a_share_whose_picker_never_opens_leaves_no_image_behind() {
        use base64::Engine as _;
        let store = std::sync::Arc::new(crate::test_fixtures::fresh_store(
            ardia_state::ids::IdGen::with_launch("share"),
        ));
        let engine: std::sync::Arc<dyn ardia_engine::BrowserEngine> =
            std::sync::Arc::new(ardia_engine::MockBrowserEngine::started());
        let app = AppCoordinator::new(
            store,
            engine,
            crate::coordinator::CoordinatorConfig {
                scratch: true,
                ..crate::coordinator::CoordinatorConfig::default()
            },
        );
        app.set_waker(|| {});
        app.start();
        for _ in 0..12 {
            if app.pump().rounds == 0 {
                break;
            }
        }
        let state = app.store().snapshot();
        let window = state.window_order[0].clone();
        let tab = state.active_tab(window.as_str()).expect("a tab").id.clone();
        let engine_tab = app.engine_tab(&tab).expect("an engine tab");
        let own = own_folder().expect("a share folder");
        let before = share_folders(own).len();
        let staged = stage(&[9, 9, 9]);
        app.share_from_context_menu(
            engine_tab,
            &json!({
                "kind": "image",
                "imageFile": staged,
                "image": base64::engine::general_purpose::STANDARD.encode([9u8, 9, 9]),
                "mimeType": "image/png",
                "url": "https://cdn.example/cat.png",
            }),
        );
        assert_eq!(share_folders(own).len(), before, "the image stayed on disk");
        assert!(!staged.exists());
    }
}
