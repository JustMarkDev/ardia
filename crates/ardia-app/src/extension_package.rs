use std::path::{Component, Path};

use base64::Engine as _;

use serde_json::{Map, Value, json};

#[cfg(unix)]
use crate::plugins::beneath::Folder;

#[cfg(unix)]
struct PackageFolder(Folder);

#[cfg(unix)]
impl PackageFolder {
    fn open(path: &Path) -> Option<Self> {
        Folder::open_chosen(path).ok().map(Self)
    }

    fn read_path_bounded(&self, relative: &str, limit: usize) -> Option<Vec<u8>> {
        self.0.read_path_bounded(relative, limit).ok().flatten()
    }
}

#[cfg(not(unix))]
struct PackageFolder(std::path::PathBuf);

#[cfg(not(unix))]
impl PackageFolder {
    fn open(path: &Path) -> Option<Self> {
        let root = std::fs::canonicalize(path).ok()?;
        root.is_dir().then_some(Self(root))
    }

    fn read_path_bounded(&self, relative: &str, limit: usize) -> Option<Vec<u8>> {
        let mut cur = self.0.clone();
        let mut parts = 0usize;
        for component in Path::new(relative).components() {
            match component {
                Component::CurDir => {}
                Component::Normal(part) => {
                    cur.push(part);
                    let meta = std::fs::symlink_metadata(&cur).ok()?;
                    if meta.file_type().is_symlink() {
                        return None;
                    }
                    parts += 1;
                }
                Component::ParentDir | Component::RootDir | Component::Prefix(_) => return None,
            }
        }
        if parts == 0 {
            return None;
        }
        let crate::opened_file::Opened::File(file, meta) =
            crate::opened_file::open(&cur, crate::opened_file::Links::Refuse)
        else {
            return None;
        };
        if !meta.is_file() || meta.len() > limit as u64 {
            return None;
        }
        let resolved = crate::opened_file::opened_path(&file)?;
        if !resolved.starts_with(&self.0) {
            return None;
        }
        crate::opened_file::read_limited(file, limit as u64)
    }
}

pub const MANIFEST_UNREADABLE: &str = "Manifest file is missing or unreadable";
const MAX_MANIFEST_BYTES: usize = 4 * 1024 * 1024;
const MAX_ICON_BYTES: usize = 1024 * 1024;
const MAX_ICON_SIDE: u32 = 512;
const MAX_ICON_DECODE: u64 = 8 * 1024 * 1024;
const ICON_SIZE: i64 = 128;
const ICON_PREVIEW: u32 = 128;
const ICON_TYPES: [&str; 6] = ["png", "jpg", "jpeg", "gif", "ico", "bmp"];
const PREVIEWED: [image::ImageFormat; 3] = [
    image::ImageFormat::Png,
    image::ImageFormat::Jpeg,
    image::ImageFormat::Bmp,
];

fn strip_relaxed_json(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    let mut quote: Option<char> = None;
    while i < chars.len() {
        let c = chars[i];
        if let Some(q) = quote {
            out.push(c);
            if c == '\\' && i + 1 < chars.len() {
                out.push(chars[i + 1]);
                i += 2;
                continue;
            }
            if c == q {
                quote = None;
            }
            i += 1;
            continue;
        }
        if c == '"' {
            quote = Some(c);
            out.push(c);
            i += 1;
            continue;
        }
        if c == '/' && chars.get(i + 1) == Some(&'/') {
            while i < chars.len() && chars[i] != '\n' {
                i += 1;
            }
            continue;
        }
        if c == '/' && chars.get(i + 1) == Some(&'*') {
            i += 2;
            while i + 1 < chars.len() && !(chars[i] == '*' && chars[i + 1] == '/') {
                i += 1;
            }
            i += 2;
            continue;
        }
        if c == ',' {
            let next = chars[i + 1..].iter().find(|n| !n.is_whitespace());
            if matches!(next, Some('}') | Some(']')) {
                i += 1;
                continue;
            }
        }
        out.push(c);
        i += 1;
    }
    out
}

fn load_object(folder: &PackageFolder, relative: &str) -> Option<Map<String, Value>> {
    let bytes = folder.read_path_bounded(relative, MAX_MANIFEST_BYTES)?;
    let text = String::from_utf8(bytes).ok()?;
    let text = text.trim_start_matches('\u{feff}');
    let value: Value = serde_json::from_str(text)
        .or_else(|_| serde_json::from_str(&strip_relaxed_json(text)))
        .ok()?;
    match value {
        Value::Object(map) => Some(map),
        _ => None,
    }
}

fn valid_messages(messages: &Map<String, Value>) -> bool {
    messages
        .values()
        .all(|entry| entry.get("message").is_some_and(Value::is_string))
}

fn messages(
    folder: &PackageFolder,
    manifest: &Map<String, Value>,
) -> Result<Map<String, Value>, String> {
    let mut candidates: Vec<String> = vec!["en_US".into(), "en".into()];
    if let Some(default) = manifest.get("default_locale").and_then(Value::as_str) {
        candidates.push(default.to_owned());
    }
    candidates.extend(["en".to_owned(), "en_US".to_owned()]);
    let mut merged = Map::new();
    let mut loaded: Vec<String> = Vec::new();
    for locale in candidates {
        if loaded.contains(&locale) || locale.contains(['/', '\\']) || locale.contains("..") {
            continue;
        }
        loaded.push(locale.clone());
        let Some(found) = load_object(folder, &format!("_locales/{locale}/messages.json")) else {
            continue;
        };
        if !valid_messages(&found) {
            return Err(format!(
                "The localization file _locales/{locale}/messages.json is invalid"
            ));
        }
        for (key, entry) in found {
            merged.entry(key).or_insert(entry);
        }
    }
    Ok(merged)
}

fn localize(value: Option<&Value>, messages: &Map<String, Value>) -> Option<String> {
    let text = value?.as_str()?;
    let Some(key) = text
        .strip_prefix("__MSG_")
        .and_then(|rest| rest.strip_suffix("__"))
        .filter(|key| !key.is_empty())
    else {
        return Some(text.to_owned());
    };
    let key = key.to_lowercase();
    let found = messages
        .iter()
        .find(|(k, _)| k.to_lowercase() == key)
        .and_then(|(_, entry)| entry.get("message"))
        .and_then(Value::as_str);
    Some(found.unwrap_or(text).to_owned())
}

fn icon_path(icons: Option<&Value>, size: i64) -> Option<String> {
    match icons? {
        Value::String(path) => Some(path.clone()),
        Value::Object(map) => {
            let mut best: Option<(&str, i64)> = None;
            for (key, value) in map {
                let (Ok(s), Some(path)) = (key.parse::<i64>(), value.as_str()) else {
                    continue;
                };
                if s <= 0 {
                    continue;
                }
                let better = match best {
                    None => true,
                    Some((_, b)) if b < size => s > b,
                    Some((_, b)) => s >= size && s < b,
                };
                if better {
                    best = Some((path, s));
                }
            }
            best.map(|(path, _)| path.to_owned())
        }
        _ => None,
    }
}

fn icon_relative(relative: &str) -> Option<String> {
    let rel = Path::new(relative.trim_start_matches('/'));
    let mut parts = Vec::new();
    for component in rel.components() {
        match component {
            Component::Normal(part) => parts.push(part.to_str()?),
            Component::CurDir => {}
            _ => return None,
        }
    }
    let extension = rel.extension()?.to_str()?.to_ascii_lowercase();
    (ICON_TYPES.contains(&extension.as_str()) && !parts.is_empty()).then(|| parts.join("/"))
}

fn icon_preview(bytes: &[u8]) -> Option<Vec<u8>> {
    let mut reader = image::ImageReader::new(std::io::Cursor::new(bytes))
        .with_guessed_format()
        .ok()?;
    if !reader
        .format()
        .is_some_and(|format| PREVIEWED.contains(&format))
    {
        return None;
    }
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(MAX_ICON_SIDE);
    limits.max_image_height = Some(MAX_ICON_SIDE);
    limits.max_alloc = Some(MAX_ICON_DECODE);
    reader.limits(limits);
    let decoded = reader.decode().ok()?;
    let shown = if decoded.width() > ICON_PREVIEW || decoded.height() > ICON_PREVIEW {
        decoded.thumbnail(ICON_PREVIEW, ICON_PREVIEW)
    } else {
        decoded
    };
    let mut png = Vec::new();
    shown
        .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
        .ok()?;
    Some(png)
}

fn icon_data(folder: &PackageFolder, relative: &str) -> Option<String> {
    let bytes = folder
        .read_path_bounded(&icon_relative(relative)?, MAX_ICON_BYTES)
        .filter(|bytes| !bytes.is_empty())?;
    let encoded = base64::engine::general_purpose::STANDARD.encode(icon_preview(&bytes)?);
    Some(format!("data:image/png;base64,{encoded}"))
}

fn strings(list: Option<&Value>) -> Vec<String> {
    list.and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default()
}

fn host_pattern(text: &str) -> bool {
    text == "<all_urls>" || text.contains("://")
}

pub fn new_tab_page(folder: &Path) -> Option<String> {
    let folder = PackageFolder::open(folder)?;
    let manifest = load_object(&folder, "manifest.json")?;
    messages(&folder, &manifest).ok()?;
    ardia_state::new_tab_extensions::manifest_new_tab_page(&Value::Object(manifest))
}

pub fn inspect_unpacked(path: &Path) -> Value {
    let Some((folder, manifest)) = PackageFolder::open(path)
        .and_then(|folder| load_object(&folder, "manifest.json").map(|found| (folder, found)))
    else {
        return json!({ "error": MANIFEST_UNREADABLE });
    };
    let messages = match messages(&folder, &manifest) {
        Ok(messages) => messages,
        Err(error) => return json!({ "error": error }),
    };
    let mut hosts: Vec<String> = Vec::new();
    let mut permissions: Vec<String> = Vec::new();
    for permission in strings(manifest.get("permissions")) {
        if host_pattern(&permission) {
            if !hosts.contains(&permission) {
                hosts.push(permission);
            }
        } else {
            permissions.push(permission);
        }
    }
    let mut add_hosts = |list: Vec<String>| {
        for host in list {
            if !hosts.contains(&host) {
                hosts.push(host);
            }
        }
    };
    add_hosts(strings(manifest.get("host_permissions")));
    if let Some(scripts) = manifest.get("content_scripts").and_then(Value::as_array) {
        for script in scripts {
            add_hosts(strings(script.get("matches")));
        }
    }
    let icon = icon_path(manifest.get("icons"), ICON_SIZE)
        .and_then(|relative| icon_data(&folder, &relative));
    let warnings = ardia_state::extension_rules::permission_warnings(&permissions, &hosts);
    json!({
        "name": localize(manifest.get("name"), &messages).unwrap_or_default(),
        "version": manifest.get("version").and_then(Value::as_str).unwrap_or_default(),
        "icon": icon,
        "permissions": permissions,
        "hostPermissions": hosts,
        "warnings": warnings,
        "path": path.to_string_lossy(),
    })
}

fn is_placeholder(value: Option<&Value>) -> bool {
    value
        .and_then(Value::as_str)
        .is_some_and(|text| text.starts_with("__MSG_") && text.ends_with("__"))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PackageSource {
    Listed,
    Bundled,
    Store,
}

fn package_sources(
    has_listed_path: bool,
    bundled_blocker: bool,
) -> impl Iterator<Item = PackageSource> {
    [
        has_listed_path.then_some(PackageSource::Listed),
        bundled_blocker.then_some(PackageSource::Bundled),
        Some(PackageSource::Store),
    ]
    .into_iter()
    .flatten()
}

fn listed_messages(folder: &Path) -> Option<Map<String, Value>> {
    let folder = PackageFolder::open(folder)?;
    let manifest = load_object(&folder, "manifest.json")?;
    messages(&folder, &manifest).ok()
}

pub fn localized_listing(listed: Value, profile_dir: &Path) -> Value {
    localized_listing_in(
        listed,
        profile_dir,
        crate::content_blocker::bundled_extension,
    )
}

fn localized_listing_in(
    mut listed: Value,
    profile_dir: &Path,
    bundled_blocker: impl Fn() -> Option<std::path::PathBuf>,
) -> Value {
    let rows = listed
        .get_mut("extensions")
        .and_then(Value::as_array_mut)
        .into_iter()
        .flatten()
        .filter_map(Value::as_object_mut);
    for row in rows {
        if !LISTED_TEXT.iter().any(|key| is_placeholder(row.get(*key))) {
            continue;
        }
        let text = |key: &str| row.get(key).and_then(Value::as_str).unwrap_or_default();
        let listed_path = text("path");
        let id = text("id");
        let found = package_sources(
            !listed_path.is_empty(),
            id == crate::content_blocker::scripts::EXTENSION_ID,
        )
        .filter_map(|source| match source {
            PackageSource::Listed => Some(std::path::PathBuf::from(listed_path)),
            PackageSource::Bundled => bundled_blocker(),
            PackageSource::Store => {
                crate::new_tab_pages::store_folder(profile_dir, id, Some(text("version")))
            }
        })
        .find_map(|folder| listed_messages(&folder));
        let Some(found) = found else {
            continue;
        };
        for key in LISTED_TEXT {
            if let Some(shown) = localize(row.get(key), &found) {
                row.insert(key.to_owned(), Value::String(shown));
            }
        }
    }
    listed
}

#[cfg(kani)]
#[kani::proof]
#[kani::unwind(5)]
fn the_bundled_blocker_folder_is_read_before_the_store_and_only_for_the_blocker() {
    let has_listed_path: bool = kani::any();
    let bundled_blocker: bool = kani::any();
    let mut sources = package_sources(has_listed_path, bundled_blocker);
    let first = sources.next();
    let second = sources.next();
    let third = sources.next();
    assert!(sources.next().is_none());
    let order = [first, second, third];
    let position = |wanted: PackageSource| order.iter().position(|seen| *seen == Some(wanted));
    assert!(position(PackageSource::Store).is_some());
    assert_eq!(position(PackageSource::Listed).is_some(), has_listed_path);
    assert_eq!(position(PackageSource::Bundled).is_some(), bundled_blocker);
    if has_listed_path {
        assert_eq!(first, Some(PackageSource::Listed));
    }
    if let Some(bundled) = position(PackageSource::Bundled) {
        assert!(bundled < position(PackageSource::Store).unwrap());
    }
}

const LISTED_TEXT: [&str; 2] = ["name", "description"];

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn folder(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "ardia-extension-package-{name}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn png_of(width: u32, height: u32) -> Vec<u8> {
        let mut png = Vec::new();
        image::DynamicImage::new_rgba8(width, height)
            .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
            .unwrap();
        png
    }

    fn preview_side(uri: &Value) -> (u32, u32) {
        let encoded = uri
            .as_str()
            .and_then(|uri| uri.strip_prefix("data:image/png;base64,"))
            .expect("a PNG data URI");
        let png = base64::engine::general_purpose::STANDARD
            .decode(encoded)
            .unwrap();
        let shown = image::load_from_memory_with_format(&png, image::ImageFormat::Png).unwrap();
        (shown.width(), shown.height())
    }

    fn localized_package(dir: &Path) {
        std::fs::create_dir_all(dir.join("_locales/en")).unwrap();
        std::fs::write(
            dir.join("_locales/en/messages.json"),
            r#"{ "extName": { "message": "uBlock Origin" }, "extShortDesc": { "message": "Finally, an efficient blocker." } }"#,
        )
        .unwrap();
        std::fs::write(
            dir.join("manifest.json"),
            r#"{ "name": "__MSG_extName__", "description": "__MSG_extShortDesc__", "default_locale": "en", "version": "1.60.0" }"#,
        )
        .unwrap();
    }

    #[test]
    fn a_listed_extension_shows_its_description_in_words_like_its_name() {
        let profile = folder("listing");
        let id = "c".repeat(32);
        let store = profile.join("Extensions").join(&id).join("1.60.0_0");
        localized_package(&store);
        let unpacked = folder("listing-unpacked");
        localized_package(&unpacked);
        let listed = json!({"extensions": [
            {"id": id, "version": "1.60.0", "name": "uBlock Origin", "description": "__MSG_extShortDesc__"},
            {"id": "d".repeat(32), "path": unpacked.to_string_lossy(), "name": "__MSG_extName__", "description": "__MSG_extShortDesc__"},
            {"id": "e".repeat(32), "version": "1.0", "name": "Plain", "description": "__MSG_gone__"},
        ]});
        let shown = localized_listing(listed, &profile);
        for row in &shown["extensions"].as_array().unwrap()[..2] {
            assert_eq!(row["name"], "uBlock Origin");
            assert_eq!(row["description"], "Finally, an efficient blocker.");
        }
        assert_eq!(shown["extensions"][2]["description"], "__MSG_gone__");
    }

    #[test]
    fn reads_name_hosts_permissions_and_icon_like_the_old_reader() {
        let dir = folder("full");
        std::fs::create_dir_all(dir.join("_locales/en")).unwrap();
        std::fs::write(
            dir.join("_locales/en/messages.json"),
            r#"{ "appName": { "message": "Tidy Tabs" } }"#,
        )
        .unwrap();
        std::fs::create_dir_all(dir.join("art")).unwrap();
        std::fs::write(dir.join("art/icon128.png"), png_of(300, 150)).unwrap();
        std::fs::write(
            dir.join("manifest.json"),
            r#"{
              // a comment
              "name": "__MSG_appName__",
              "version": "1.2",
              "icons": { "16": "nope.png", "128": "./art/icon128.png", },
              "permissions": ["tabs", "https://a.com/*"],
              "host_permissions": ["https://a.com/*", "https://b.com/*"],
              "content_scripts": [{ "matches": ["https://c.com/*"] }],
            }"#,
        )
        .unwrap();
        let info = inspect_unpacked(&dir);
        assert_eq!(info["name"], "Tidy Tabs");
        assert_eq!(info["version"], "1.2");
        assert_eq!(info["permissions"], json!(["tabs"]));
        assert_eq!(
            info["hostPermissions"],
            json!(["https://a.com/*", "https://b.com/*", "https://c.com/*"])
        );
        assert_eq!(
            info["warnings"],
            json!([
                "Read and change your data on a.com, b.com, and c.com",
                "Read your browsing history"
            ])
        );
        assert_eq!(preview_side(&info["icon"]), (128, 64));
        assert_eq!(info["path"], dir.to_string_lossy().as_ref());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn missing_manifest_and_bad_locales_answer_the_old_errors() {
        let dir = folder("bad");
        assert_eq!(inspect_unpacked(&dir)["error"], MANIFEST_UNREADABLE);
        std::fs::create_dir_all(dir.join("_locales/en")).unwrap();
        std::fs::write(dir.join("_locales/en/messages.json"), r#"{ "x": 3 }"#).unwrap();
        std::fs::write(dir.join("manifest.json"), r#"{ "name": "x" }"#).unwrap();
        assert_eq!(
            inspect_unpacked(&dir)["error"],
            "The localization file _locales/en/messages.json is invalid"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn every_listing_source_combination_reads_the_bundled_blocker_only_for_its_row() {
        for has_listed_path in [false, true] {
            for bundled_blocker in [false, true] {
                let order: Vec<_> = package_sources(has_listed_path, bundled_blocker).collect();
                let expected: Vec<_> = [
                    has_listed_path.then_some(PackageSource::Listed),
                    bundled_blocker.then_some(PackageSource::Bundled),
                    Some(PackageSource::Store),
                ]
                .into_iter()
                .flatten()
                .collect();
                assert_eq!(order, expected, "{has_listed_path} {bundled_blocker}");
            }
        }
    }

    #[test]
    fn the_bundled_content_blocker_is_localized_from_the_app_resources() {
        let profile = folder("bundled-profile");
        let resources = folder("bundled-resources");
        let ublock = resources.join("Extensions").join("ublock");
        localized_package(&ublock);
        let bundled = crate::content_blocker::bundled_extension_in(&resources);
        assert_eq!(bundled.as_deref(), Some(ublock.as_path()));
        let blocker = crate::content_blocker::scripts::EXTENSION_ID;
        let listed = json!({"extensions": [
            {"id": blocker, "version": "1.60.0", "location": "COMPONENT", "name": "uBlock Origin", "description": "__MSG_extShortDesc__"},
            {"id": "f".repeat(32), "version": "1.60.0", "name": "__MSG_extName__", "description": "__MSG_extShortDesc__"},
        ]});
        let shown = localized_listing_in(listed.clone(), &profile, || bundled.clone());
        assert_eq!(shown["extensions"][0]["name"], "uBlock Origin");
        assert_eq!(
            shown["extensions"][0]["description"],
            "Finally, an efficient blocker."
        );
        assert_eq!(
            shown["extensions"][1]["description"], "__MSG_extShortDesc__",
            "another extension never borrows the bundled blocker's messages"
        );
        let unbundled = localized_listing_in(listed, &profile, || None);
        assert_eq!(
            unbundled["extensions"][0]["description"],
            "__MSG_extShortDesc__"
        );
        let _ = std::fs::remove_dir_all(&profile);
        let _ = std::fs::remove_dir_all(&resources);
    }

    #[cfg(unix)]
    fn fifo(path: &Path) {
        let name = std::ffi::CString::new(path.as_os_str().as_encoded_bytes()).unwrap();
        assert_eq!(unsafe { libc::mkfifo(name.as_ptr(), 0o600) }, 0);
    }

    #[cfg(unix)]
    fn within_seconds<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> T {
        let (sent, got) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = sent.send(work());
        });
        got.recv_timeout(std::time::Duration::from_secs(10))
            .expect("the reader returned instead of waiting on the file")
    }

    #[cfg(unix)]
    #[test]
    fn a_fifo_manifest_locale_or_icon_is_refused_without_waiting_for_a_writer() {
        let dir = folder("fifo");
        std::fs::create_dir_all(dir.join("_locales/en")).unwrap();
        fifo(&dir.join("_locales/en/messages.json"));
        fifo(&dir.join("icon.png"));
        std::fs::write(
            dir.join("manifest.json"),
            r#"{ "name": "Pipes", "icons": { "128": "icon.png" } }"#,
        )
        .unwrap();
        let read = dir.clone();
        let info = within_seconds(move || inspect_unpacked(&read));
        assert_eq!(info["name"], "Pipes");
        assert_eq!(info["icon"], Value::Null);
        std::fs::remove_file(dir.join("manifest.json")).unwrap();
        fifo(&dir.join("manifest.json"));
        let read = dir.clone();
        let info = within_seconds(move || inspect_unpacked(&read));
        assert_eq!(info["error"], MANIFEST_UNREADABLE);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn a_symlinked_manifest_locale_or_icon_is_not_followed_out_of_the_folder() {
        let dir = folder("links");
        let outside = folder("links-outside");
        std::fs::write(outside.join("logo.png"), [1u8, 2, 3]).unwrap();
        std::fs::write(outside.join("manifest.json"), r#"{ "name": "Elsewhere" }"#).unwrap();
        std::fs::create_dir_all(outside.join("en")).unwrap();
        std::fs::write(
            outside.join("en/messages.json"),
            r#"{ "appName": { "message": "Borrowed" } }"#,
        )
        .unwrap();
        std::os::unix::fs::symlink(outside.join("logo.png"), dir.join("icon.png")).unwrap();
        std::os::unix::fs::symlink(&outside, dir.join("art")).unwrap();
        std::fs::create_dir_all(dir.join("_locales")).unwrap();
        std::os::unix::fs::symlink(outside.join("en"), dir.join("_locales/en")).unwrap();
        std::fs::write(
            dir.join("manifest.json"),
            r#"{ "name": "__MSG_appName__", "icons": { "48": "icon.png", "128": "art/logo.png" } }"#,
        )
        .unwrap();
        let info = inspect_unpacked(&dir);
        assert_eq!(info["name"], "__MSG_appName__");
        assert_eq!(info["icon"], Value::Null);
        std::fs::remove_file(dir.join("manifest.json")).unwrap();
        std::os::unix::fs::symlink(outside.join("manifest.json"), dir.join("manifest.json"))
            .unwrap();
        assert_eq!(inspect_unpacked(&dir)["error"], MANIFEST_UNREADABLE);
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&outside);
    }

    #[test]
    fn an_icon_is_previewed_only_within_its_byte_side_and_decode_limits() {
        let dir = folder("large");
        let mut big = png_of(4, 4);
        big.resize(MAX_ICON_BYTES + 1, 0);
        std::fs::write(dir.join("big.png"), big).unwrap();
        std::fs::write(dir.join("wide.png"), png_of(MAX_ICON_SIDE + 1, 1)).unwrap();
        std::fs::write(dir.join("mislabeled.jpg"), png_of(64, 64)).unwrap();
        std::fs::write(dir.join("noise.png"), [7u8; 64]).unwrap();
        let mut webp = Vec::new();
        image::DynamicImage::new_rgba8(8, 8)
            .write_to(
                &mut std::io::Cursor::new(&mut webp),
                image::ImageFormat::WebP,
            )
            .unwrap();
        std::fs::write(dir.join("named.png"), webp).unwrap();
        let mut gif = Vec::new();
        image::DynamicImage::new_rgba8(8, 8)
            .write_to(&mut std::io::Cursor::new(&mut gif), image::ImageFormat::Gif)
            .unwrap();
        std::fs::write(dir.join("frames.gif"), gif).unwrap();
        std::fs::write(
            dir.join("outside.svg"),
            r#"<svg xmlns="http://www.w3.org/2000/svg"><image href="/etc/hosts"/></svg>"#,
        )
        .unwrap();
        let opened = PackageFolder::open(&dir).unwrap();
        assert_eq!(icon_data(&opened, "big.png"), None);
        assert_eq!(icon_data(&opened, "wide.png"), None, "over the side limit");
        assert_eq!(icon_data(&opened, "noise.png"), None);
        assert_eq!(
            icon_data(&opened, "outside.svg"),
            None,
            "SVG isn't previewed"
        );
        assert_eq!(
            icon_data(&opened, "named.png"),
            None,
            "WebP bytes aren't previewed whatever the name says"
        );
        assert_eq!(
            icon_data(&opened, "frames.gif"),
            None,
            "GIF frames can outgrow the checked canvas, so GIF isn't previewed"
        );
        let shown = icon_data(&opened, "mislabeled.jpg").map(Value::String);
        assert_eq!(
            shown.as_ref().map(preview_side),
            Some((64, 64)),
            "the format comes from the bytes"
        );
        assert!(shown.unwrap().as_str().unwrap().len() < 256 * 1024);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn icons_outside_the_folder_or_of_other_types_are_refused() {
        let dir = folder("icons");
        std::fs::write(dir.join("a.txt"), [1u8]).unwrap();
        std::fs::write(dir.join("empty.png"), []).unwrap();
        let opened = PackageFolder::open(&dir).unwrap();
        assert_eq!(icon_data(&opened, "../x.png"), None);
        assert_eq!(icon_data(&opened, "a.txt"), None);
        assert_eq!(icon_data(&opened, "missing.png"), None);
        assert_eq!(icon_data(&opened, "empty.png"), None);
        assert_eq!(icon_relative("/./art/a.PNG"), Some("art/a.PNG".into()));
        assert_eq!(icon_relative("art/a.svg"), None);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
