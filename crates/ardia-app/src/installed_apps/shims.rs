use std::collections::HashMap;
use std::ffi::OsStr;
use std::path::{Component, Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

use super::{InstalledApp, ShimsFolder};
use crate::control_scope::PerScope;

const SHIMS_RECHECK_AFTER: Duration = Duration::from_secs(2);
const MULTI_PROFILE_DIR: &str = "-";

type ShimProfiles = HashMap<String, Vec<String>>;

#[derive(Default)]
struct ShimsCache {
    checked: Option<(PathBuf, PathBuf, Instant)>,
    seen: Stamps,
    apps: Vec<ShimApp>,
    shim_profiles: ShimProfiles,
    reading: bool,
}

#[derive(Clone, Copy, Default)]
struct Stamps {
    shims: Option<SystemTime>,
    local_state: Option<SystemTime>,
}

struct Reading {
    apps: Option<Vec<ShimApp>>,
    profiles: Option<ShimProfiles>,
    seen: Stamps,
}

#[derive(PartialEq, Eq)]
struct ShimApp {
    name: String,
    path: PathBuf,
    user_data_dir: PathBuf,
    shortcut_id: Option<String>,
    profile_dir: Option<String>,
    origin: String,
}

struct ShimPlist {
    name: String,
    user_data_dir: String,
    start_url: String,
    shortcut_id: Option<String>,
    profile_dir: Option<String>,
}

static CACHE: PerScope<ShimsCache> = PerScope::new();

pub(super) fn installed_app_matching(
    folder: &ShimsFolder,
    url: &str,
    now: Instant,
) -> (Option<InstalledApp>, bool) {
    let Some(origin) = origin_of(url) else {
        return (None, false);
    };
    CACHE.with(|cache| {
        if !cache.covers(folder) {
            return (None, true);
        }
        let app = cache
            .apps
            .iter()
            .find(|app| app.origin == origin && matches_profile(app, folder, &cache.shim_profiles))
            .map(|app| InstalledApp {
                name: app.name.clone(),
                path: app.path.clone(),
                app_id: app
                    .shortcut_id
                    .clone()
                    .or_else(|| app_id_from_data_dir(&app.user_data_dir).map(str::to_owned)),
                profile_folder: profile_folder_of(app, folder),
            });
        (app, cache.is_stale(now))
    })
}

impl ShimsCache {
    fn covers(&self, folder: &ShimsFolder) -> bool {
        self.checked.as_ref().is_some_and(|(dir, chromium, _)| {
            *dir == folder.dir && *chromium == folder.chromium_dir
        })
    }

    fn is_stale(&self, now: Instant) -> bool {
        self.checked
            .as_ref()
            .is_none_or(|(_, _, at)| now.saturating_duration_since(*at) >= SHIMS_RECHECK_AFTER)
    }
}

pub(super) fn finish_reading() {
    CACHE.with(|cache| cache.reading = false);
}

pub(super) fn claim_reading() -> bool {
    CACHE.with(|cache| !std::mem::replace(&mut cache.reading, true))
}

pub(super) fn read(folder: &ShimsFolder, began: Instant) -> bool {
    let seen = CACHE.with(|cache| cache.covers(folder).then_some(cache.seen));
    commit(folder, Reading::of(folder, seen), began)
}

fn commit(folder: &ShimsFolder, reading: Reading, began: Instant) -> bool {
    CACHE.with(|cache| {
        let newer = cache.checked.as_ref().is_some_and(|(_, _, at)| *at > began);
        if newer {
            return false;
        }
        let changed = reading
            .apps
            .as_ref()
            .is_some_and(|apps| *apps != cache.apps)
            || reading
                .profiles
                .as_ref()
                .is_some_and(|profiles| *profiles != cache.shim_profiles);
        if let Some(apps) = reading.apps {
            cache.apps = apps;
        }
        if let Some(profiles) = reading.profiles {
            cache.shim_profiles = profiles;
        }
        cache.seen = reading.seen;
        cache.checked = Some((folder.dir.clone(), folder.chromium_dir.clone(), began));
        changed
    })
}

fn modified_at(path: &Path) -> Option<SystemTime> {
    std::fs::metadata(path)
        .and_then(|meta| meta.modified())
        .ok()
}

impl Reading {
    fn of(folder: &ShimsFolder, seen: Option<Stamps>) -> Self {
        let known = seen.unwrap_or_default();
        let shims = modified_at(&folder.dir);
        let (apps, shims) = if seen.is_some() && shims.is_some() && shims == known.shims {
            (None, shims)
        } else {
            match scan(&folder.dir) {
                Ok(apps) => (Some(apps), shims),
                Err(_) => (Some(Vec::new()), None),
            }
        };
        let path = folder.chromium_dir.join("Local State");
        let local_state = modified_at(&path);
        let (profiles, local_state) =
            if seen.is_some() && local_state.is_some() && local_state == known.local_state {
                (None, local_state)
            } else {
                match read_app_shim_profiles(&path) {
                    Ok(profiles) => (Some(profiles), local_state),
                    Err(problem) => {
                        let forget =
                            seen.is_none() || problem.kind() == std::io::ErrorKind::NotFound;
                        (forget.then(ShimProfiles::new), None)
                    }
                }
            };
        Self {
            apps,
            profiles,
            seen: Stamps { shims, local_state },
        }
    }
}

fn matches_profile(app: &ShimApp, folder: &ShimsFolder, shim_profiles: &ShimProfiles) -> bool {
    let Ok(relative) = app.user_data_dir.strip_prefix(&folder.chromium_dir) else {
        return false;
    };
    let Some(Component::Normal(first)) = relative.components().next() else {
        return false;
    };
    if first == OsStr::new(folder.profile_folder.as_str()) {
        return true;
    }
    if first != OsStr::new(MULTI_PROFILE_DIR) {
        return false;
    }
    let app_id = app
        .shortcut_id
        .as_deref()
        .or_else(|| app_id_from_data_dir(&app.user_data_dir));
    if let Some(installed) = app_id.and_then(|id| shim_profiles.get(id)) {
        return installed.iter().any(|name| name == &folder.profile_folder);
    }
    match app.profile_dir.as_deref() {
        Some(profile) => profile == folder.profile_folder,
        None => true,
    }
}

fn app_id_from_data_dir(path: &Path) -> Option<&str> {
    path.file_name()
        .and_then(OsStr::to_str)
        .and_then(|name| name.strip_prefix("_crx_"))
        .filter(|id| !id.is_empty())
}

fn profile_folder_of(app: &ShimApp, folder: &ShimsFolder) -> Option<String> {
    let relative = app.user_data_dir.strip_prefix(&folder.chromium_dir).ok()?;
    match relative.components().next() {
        Some(Component::Normal(first)) => {
            let name = first.to_str()?;
            (name != MULTI_PROFILE_DIR).then(|| name.to_owned())
        }
        _ => None,
    }
}

fn read_app_shim_profiles(path: &Path) -> std::io::Result<ShimProfiles> {
    let raw = std::fs::read_to_string(path)?;
    let parsed: serde_json::Value = serde_json::from_str(&raw)
        .map_err(|err| std::io::Error::new(std::io::ErrorKind::InvalidData, err))?;
    let mut out = HashMap::new();
    let Some(shims) = parsed
        .get("app_shims")
        .and_then(serde_json::Value::as_object)
    else {
        return Ok(out);
    };
    for (app_id, entry) in shims {
        let Some(profiles) = entry
            .get("installed_profiles")
            .and_then(serde_json::Value::as_array)
        else {
            continue;
        };
        let names = profiles
            .iter()
            .filter_map(serde_json::Value::as_str)
            .map(str::to_owned)
            .collect();
        out.insert(app_id.clone(), names);
    }
    Ok(out)
}

fn scan(dir: &Path) -> std::io::Result<Vec<ShimApp>> {
    let entries = std::fs::read_dir(dir)?;
    let mut apps: Vec<ShimApp> = entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|app_dir| app_dir.extension().is_some_and(|ext| ext == "app"))
        .filter_map(|app_dir| {
            let plist = read_shim_plist(&app_dir.join("Contents/Info.plist"))?;
            Some(ShimApp {
                name: plist.name,
                path: app_dir,
                user_data_dir: PathBuf::from(plist.user_data_dir),
                shortcut_id: plist.shortcut_id,
                profile_dir: plist.profile_dir,
                origin: origin_of(&plist.start_url)?,
            })
        })
        .collect();
    apps.sort_by(|a, b| a.name.cmp(&b.name).then_with(|| a.path.cmp(&b.path)));
    Ok(apps)
}

fn read_shim_plist(path: &Path) -> Option<ShimPlist> {
    let plist = std::fs::read_to_string(path).ok()?;
    let name = plist_string(&plist, "CrAppModeShortcutName")?;
    let start_url = plist_string(&plist, "CrAppModeShortcutURL")?;
    let user_data_dir = plist_string(&plist, "CrAppModeUserDataDir")?;
    let shortcut_id = plist_string(&plist, "CrAppModeShortcutID").filter(|v| !v.is_empty());
    let profile_dir = plist_string(&plist, "CrAppModeProfileDir").filter(|v| !v.is_empty());
    Some(ShimPlist {
        name,
        user_data_dir,
        start_url,
        shortcut_id,
        profile_dir,
    })
}

fn plist_string(plist: &str, key: &str) -> Option<String> {
    let key_open = format!("<key>{key}</key>");
    let key_at = plist.find(&key_open)?;
    let value = plist[key_at + key_open.len()..]
        .trim_start()
        .strip_prefix("<string>")?;
    let value_end = value.find("</string>")?;
    Some(unescape(&value[..value_end]))
}

fn unescape(text: &str) -> String {
    if !text.contains('&') {
        return text.to_owned();
    }
    text.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&amp;", "&")
}

fn origin_of(url: &str) -> Option<String> {
    let parsed = url::Url::parse(url.trim()).ok()?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return None;
    }
    let host = parsed.host_str()?;
    match parsed.port() {
        Some(port) => Some(format!("{}://{host}:{port}", parsed.scheme())),
        None => Some(format!("{}://{host}", parsed.scheme())),
    }
}

#[cfg(test)]
fn clear_injected_shims() {
    CACHE.with(|cache| *cache = ShimsCache::default());
}

#[cfg(test)]
mod tests {
    use super::super::{captured_profile, captures_link_for_app};
    use super::*;
    use crate::coordinator::AppCoordinator;

    fn write_shim(dir: &Path, name: &str, start_url: &str, data_dir: &Path) {
        write_shim_with(dir, name, start_url, data_dir, None, None);
    }

    fn write_shim_with(
        dir: &Path,
        name: &str,
        start_url: &str,
        data_dir: &Path,
        shortcut_id: Option<&str>,
        profile_dir: Option<&str>,
    ) {
        let app = dir.join(format!("{name}.app/Contents"));
        std::fs::create_dir_all(&app).unwrap();
        let extra_id = shortcut_id
            .map(|id| format!("<key>CrAppModeShortcutID</key><string>{id}</string>"))
            .unwrap_or_default();
        let extra_profile = profile_dir
            .map(|p| format!("<key>CrAppModeProfileDir</key><string>{p}</string>"))
            .unwrap_or_default();
        let plist = format!(
            "<plist><dict>\
             <key>CrAppModeShortcutName</key><string>{name}</string>\
             <key>CrAppModeShortcutURL</key><string>{start_url}</string>\
             <key>CrAppModeUserDataDir</key><string>{}</string>\
             {extra_id}{extra_profile}\
             </dict></plist>",
            data_dir.to_string_lossy()
        );
        std::fs::write(app.join("Info.plist"), plist).unwrap();
    }

    fn matching(folder: &ShimsFolder, url: &str) -> Option<InstalledApp> {
        matching_at(folder, url, Instant::now())
    }

    fn matching_at(folder: &ShimsFolder, url: &str, now: Instant) -> Option<InstalledApp> {
        let (app, stale) = installed_app_matching(folder, url, now);
        if !stale {
            return app;
        }
        read(folder, now);
        installed_app_matching(folder, url, now).0
    }

    fn chromium_dir() -> PathBuf {
        PathBuf::from("/Users/me").join("Ardia").join("Chromium")
    }

    fn folder(dir: &Path, profile: &str) -> ShimsFolder {
        ShimsFolder {
            dir: dir.to_path_buf(),
            chromium_dir: chromium_dir(),
            profile_folder: profile.to_owned(),
        }
    }

    fn web_app_dir(profile: &str, id: &str) -> PathBuf {
        chromium_dir()
            .join(profile)
            .join("Web Applications")
            .join(id)
    }

    #[test]
    fn plist_values_are_read_and_unescaped() {
        let scratch = tempfile::tempdir().unwrap();
        write_shim(
            scratch.path(),
            "Notes",
            "https://notes.example/?a=1&amp;b=2",
            &web_app_dir("Default", "_crx_1"),
        );
        let app = scratch.path().join("Notes.app");
        let plist = read_shim_plist(&app.join("Contents/Info.plist")).unwrap();
        assert_eq!(plist.name, "Notes");
        assert_eq!(plist.start_url, "https://notes.example/?a=1&b=2");
        assert_eq!(
            plist.user_data_dir,
            web_app_dir("Default", "_crx_1").to_string_lossy()
        );
        assert!(read_shim_plist(Path::new("/no/such/plist")).is_none());
        let keyless = scratch.path().join("Keyless.app/Contents");
        std::fs::create_dir_all(&keyless).unwrap();
        std::fs::write(keyless.join("Info.plist"), "<plist><dict/></plist>").unwrap();
        assert!(read_shim_plist(&keyless.join("Info.plist")).is_none());
    }

    #[test]
    fn a_key_without_a_string_value_does_not_borrow_the_next_keys_string() {
        let plist = "<dict>\n\t<key>CrAppModeShortcutURL</key>\n\t<true/>\n\
                     \t<key>CrBundleIdentifier</key>\n\t<string>https://other.test/</string>\n</dict>";
        assert_eq!(plist_string(plist, "CrAppModeShortcutURL"), None);
        let spaced = "<key>CrAppModeShortcutName</key>\n\t\t<string>Mail</string>";
        assert_eq!(
            plist_string(spaced, "CrAppModeShortcutName").as_deref(),
            Some("Mail")
        );
    }

    #[test]
    fn origins_match_on_scheme_host_and_port() {
        assert_eq!(
            origin_of("https://www.youtube.com/watch?v=x"),
            Some("https://www.youtube.com".into())
        );
        assert_eq!(
            origin_of("http://example.com:8080/page"),
            Some("http://example.com:8080".into())
        );
        assert_eq!(
            origin_of("https://secure.test"),
            Some("https://secure.test".into())
        );
        assert_eq!(origin_of("about:blank"), None);
        assert_eq!(origin_of("file:///tmp/a.html"), None);
        assert_eq!(
            origin_of("https://user:pass@host.test/"),
            Some("https://host.test".into())
        );
        assert_eq!(
            origin_of("https://example.com:443/"),
            Some("https://example.com".into())
        );
        assert_eq!(
            origin_of("HTTPS://WWW.Example.COM/"),
            Some("https://www.example.com".into())
        );
        assert_eq!(
            origin_of("http://[::1]:3000/app"),
            Some("http://[::1]:3000".into())
        );
        assert_eq!(origin_of("https://"), None);
    }

    #[test]
    fn matching_uses_the_start_url_origin_and_skips_other_data_dirs() {
        let _scope = crate::control_scope::ControlScope::isolated();
        let scratch = tempfile::tempdir().unwrap();
        write_shim(
            scratch.path(),
            "YouTube",
            "https://www.youtube.com/?feature=ytca",
            &web_app_dir("Default", "_crx_1"),
        );
        write_shim(
            scratch.path(),
            "Chrome",
            "https://www.youtube.com/",
            &Path::new("/Users/me/Library/Application Support/Google/Chrome")
                .join("Default")
                .join("Web Applications")
                .join("_crx_9"),
        );
        write_shim(
            scratch.path(),
            "Notes",
            "https://notes.test/app",
            &web_app_dir("Default", "_crx_2"),
        );
        let f = folder(scratch.path(), "Default");
        clear_injected_shims();
        let matched = matching(&f, "https://www.youtube.com/watch?v=1").unwrap();
        assert_eq!(
            matched.name, "YouTube",
            "the Chrome-data-dir shim is skipped"
        );
        let notes = matching(&f, "https://notes.test/other/path").unwrap();
        assert_eq!(notes.name, "Notes");
        assert!(matching(&f, "https://elsewhere.test/").is_none());
        assert!(matching(&f, "about:blank").is_none());
        clear_injected_shims();
    }

    #[test]
    fn an_app_installed_in_another_profile_does_not_match() {
        let _scope = crate::control_scope::ControlScope::isolated();
        let scratch = tempfile::tempdir().unwrap();
        write_shim(
            scratch.path(),
            "Work Mail",
            "https://mail.test/",
            &web_app_dir("Profile work", "_crx_1"),
        );
        write_shim(
            scratch.path(),
            "Ten Mail",
            "https://ten.test/",
            &web_app_dir("Profile 10", "_crx_2"),
        );
        clear_injected_shims();
        assert!(matching(&folder(scratch.path(), "Default"), "https://mail.test/").is_none());
        assert_eq!(
            matching(
                &folder(scratch.path(), "Profile work"),
                "https://mail.test/"
            )
            .map(|app| app.name)
            .as_deref(),
            Some("Work Mail")
        );
        assert!(matching(&folder(scratch.path(), "Profile 1"), "https://ten.test/").is_none());
        clear_injected_shims();
    }

    #[test]
    fn multi_profile_shims_follow_local_state_installed_profiles() {
        let _scope = crate::control_scope::ControlScope::isolated();
        let scratch = tempfile::tempdir().unwrap();
        let shims = scratch.path().join("shims");
        let chromium = scratch.path().join("Chromium");
        std::fs::create_dir_all(&chromium).unwrap();
        let multi = chromium.join("-").join("Web Applications");
        write_shim_with(
            &shims,
            "YouTube",
            "https://www.youtube.com/",
            &multi.join("_crx_ytapp"),
            Some("ytapp"),
            Some(""),
        );
        write_shim_with(
            &shims,
            "Removed",
            "https://removed.test/",
            &multi.join("_crx_gone"),
            Some("gone"),
            Some(""),
        );
        write_shim_with(
            &shims,
            "Fresh",
            "https://fresh.test/",
            &multi.join("_crx_fresh"),
            Some("fresh"),
            Some(""),
        );
        std::fs::write(
            chromium.join("Local State"),
            r#"{"app_shims":{"ytapp":{"installed_profiles":["Profile work"]},"gone":{"installed_profiles":[]}}}"#,
        )
        .unwrap();
        let for_profile = |profile: &str| ShimsFolder {
            dir: shims.clone(),
            chromium_dir: chromium.clone(),
            profile_folder: profile.to_owned(),
        };
        clear_injected_shims();
        assert!(matching(&for_profile("Default"), "https://www.youtube.com/watch?v=1").is_none());
        assert_eq!(
            matching(
                &for_profile("Profile work"),
                "https://www.youtube.com/watch?v=1"
            )
            .map(|app| app.name)
            .as_deref(),
            Some("YouTube")
        );
        assert!(matching(&for_profile("Profile work"), "https://removed.test/").is_none());
        assert_eq!(
            matching(&for_profile("Default"), "https://fresh.test/")
                .map(|app| app.name)
                .as_deref(),
            Some("Fresh")
        );
        let local_state = chromium.join("Local State");
        std::fs::write(&local_state, "{broken").unwrap();
        let bumped = SystemTime::now() + Duration::from_secs(5);
        std::fs::File::options()
            .write(true)
            .open(&local_state)
            .unwrap()
            .set_modified(bumped)
            .unwrap();
        let later = Instant::now() + SHIMS_RECHECK_AFTER + Duration::from_secs(5);
        assert!(
            matching_at(
                &for_profile("Default"),
                "https://www.youtube.com/watch?v=1",
                later
            )
            .is_none(),
            "a failed Local State read keeps the last confirmed profile membership"
        );
        std::fs::write(
            &local_state,
            r#"{"app_shims":{"ytapp":{"installed_profiles":["Default","Profile work"]}}}"#,
        )
        .unwrap();
        let recovered = later + SHIMS_RECHECK_AFTER + Duration::from_secs(5);
        assert_eq!(
            matching_at(
                &for_profile("Default"),
                "https://www.youtube.com/watch?v=1",
                recovered
            )
            .map(|app| app.name)
            .as_deref(),
            Some("YouTube"),
            "a failed Local State read stays retryable once the file recovers"
        );
        clear_injected_shims();
    }

    #[test]
    fn a_shown_page_never_waits_for_the_first_read_or_a_recheck() {
        let _scope = crate::control_scope::ControlScope::isolated();
        let scratch = tempfile::tempdir().unwrap();
        let write = |name: &str, id: &str| {
            let url = format!("https://{}.test/", name.to_lowercase());
            write_shim(scratch.path(), name, &url, &web_app_dir("Default", id));
        };
        write("First", "_crx_1");
        let f = folder(scratch.path(), "Default");
        let start = Instant::now();
        let shown = |url: &str, now: Instant| {
            let (app, stale) = installed_app_matching(&f, url, now);
            (app.map(|app| app.name), stale)
        };
        clear_injected_shims();
        assert_eq!(shown("https://first.test/", start), (None, true));
        assert!(claim_reading());
        assert!(!claim_reading(), "one read at a time");
        assert!(read(&f, start), "the first read finds the app");
        assert_eq!(
            shown("https://first.test/", start),
            (Some("First".into()), false)
        );

        write("Second", "_crx_2");
        let later = start + SHIMS_RECHECK_AFTER;
        assert_eq!(
            shown("https://first.test/", later),
            (Some("First".into()), true),
            "a stale answer still shows while the folder is read again"
        );
        assert_eq!(shown("https://second.test/", later), (None, true));
        finish_reading();
        assert!(claim_reading(), "a finished read lets the next one start");
        read(&f, later);
        assert_eq!(
            shown("https://second.test/", later),
            (Some("Second".into()), false)
        );
        assert!(!read(&f, later), "nothing changed, so nothing redraws");
        clear_injected_shims();
    }

    #[test]
    fn a_slow_scan_never_replaces_a_newer_one() {
        let _scope = crate::control_scope::ControlScope::isolated();
        let scratch = tempfile::tempdir().unwrap();
        let f = folder(scratch.path(), "Default");
        clear_injected_shims();
        let began = Instant::now();
        let slow = Reading::of(&f, None);
        write_shim(
            scratch.path(),
            "Notes",
            "https://notes.test/",
            &web_app_dir("Default", "_crx_1"),
        );
        let later = began + Duration::from_millis(1);
        assert!(read(&f, later));
        assert!(!commit(&f, slow, began), "the older scan is dropped");
        let shown = installed_app_matching(&f, "https://notes.test/", later).0;
        assert_eq!(shown.map(|app| app.name).as_deref(), Some("Notes"));
        clear_injected_shims();
    }

    #[test]
    fn an_app_taken_out_of_a_profile_is_not_opened_from_a_remembered_answer() {
        let _scope = crate::control_scope::ControlScope::isolated();
        let scratch = tempfile::tempdir().unwrap();
        write_shim(
            scratch.path(),
            "Notes",
            "https://notes.test/",
            &web_app_dir("Default", "_crx_1"),
        );
        let f = folder(scratch.path(), "Default");
        clear_injected_shims();
        let start = Instant::now();
        read(&f, start);
        std::fs::remove_dir_all(scratch.path().join("Notes.app")).unwrap();
        let acted = start + Duration::from_millis(1);
        let shown = installed_app_matching(&f, "https://notes.test/", acted).0;
        assert!(shown.is_some(), "the button may still show it");
        read(&f, acted);
        assert!(
            installed_app_matching(&f, "https://notes.test/", acted)
                .0
                .is_none()
        );
        clear_injected_shims();
    }

    #[test]
    fn a_sibling_of_the_chromium_dir_is_skipped() {
        let _scope = crate::control_scope::ControlScope::isolated();
        let scratch = tempfile::tempdir().unwrap();
        write_shim(
            scratch.path(),
            "Other",
            "https://www.youtube.com/",
            &chromium_dir()
                .with_file_name("ChromiumOther")
                .join("Default"),
        );
        clear_injected_shims();
        assert!(
            matching(
                &folder(scratch.path(), "Default"),
                "https://www.youtube.com/"
            )
            .is_none()
        );
        clear_injected_shims();
    }

    #[cfg(unix)]
    #[test]
    fn a_rescan_follows_a_different_shims_folder() {
        let _scope = crate::control_scope::ControlScope::isolated();
        let first = tempfile::tempdir().unwrap();
        let second = tempfile::tempdir().unwrap();
        write_shim(
            first.path(),
            "First",
            "https://first.test/",
            &web_app_dir("Default", "_crx_1"),
        );
        write_shim(
            second.path(),
            "Second",
            "https://second.test/",
            &web_app_dir("Default", "_crx_2"),
        );
        let stamp = std::fs::metadata(first.path()).unwrap().modified().unwrap();
        std::fs::File::open(second.path())
            .unwrap()
            .set_modified(stamp)
            .unwrap();
        clear_injected_shims();
        assert!(matching(&folder(first.path(), "Default"), "https://first.test/").is_some());
        assert_eq!(
            matching(&folder(second.path(), "Default"), "https://second.test/")
                .map(|app| app.name)
                .as_deref(),
            Some("Second")
        );
        clear_injected_shims();
    }

    #[test]
    fn a_new_shim_shows_once_the_recheck_interval_passes() {
        let _scope = crate::control_scope::ControlScope::isolated();
        let scratch = tempfile::tempdir().unwrap();
        let shims = scratch.path().join("Chromium Apps.localized");
        let f = folder(&shims, "Default");
        let start = Instant::now();
        clear_injected_shims();
        assert!(matching_at(&f, "https://late.test/", start).is_none());
        write_shim(
            &shims,
            "Late",
            "https://late.test/",
            &web_app_dir("Default", "_crx_1"),
        );
        assert!(
            matching_at(&f, "https://late.test/", start + Duration::from_millis(500)).is_none(),
            "the folder isn't checked again within the interval"
        );
        assert_eq!(
            matching_at(
                &f,
                "https://late.test/",
                start + SHIMS_RECHECK_AFTER + Duration::from_millis(1)
            )
            .map(|app| app.name)
            .as_deref(),
            Some("Late")
        );
        clear_injected_shims();
    }

    #[cfg(unix)]
    #[test]
    fn an_unreadable_shims_folder_retries_after_the_recheck_interval() {
        use std::os::unix::fs::PermissionsExt;

        let _scope = crate::control_scope::ControlScope::isolated();
        let scratch = tempfile::tempdir().unwrap();
        let shims = scratch.path().join("shims");
        write_shim(
            &shims,
            "Locked",
            "https://locked.test/",
            &web_app_dir("Default", "_crx_1"),
        );
        std::fs::set_permissions(&shims, std::fs::Permissions::from_mode(0o000)).unwrap();
        if std::fs::read_dir(&shims).is_ok() {
            std::fs::set_permissions(&shims, std::fs::Permissions::from_mode(0o755)).unwrap();
            return;
        }
        let f = folder(&shims, "Default");
        let start = Instant::now();
        clear_injected_shims();
        assert!(matching_at(&f, "https://locked.test/", start).is_none());
        std::fs::set_permissions(&shims, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(
            matching_at(
                &f,
                "https://locked.test/",
                start + SHIMS_RECHECK_AFTER + Duration::from_millis(1)
            )
            .map(|app| app.name)
            .as_deref(),
            Some("Locked")
        );
        clear_injected_shims();
    }

    #[test]
    fn a_non_ascii_host_does_not_panic() {
        assert_eq!(
            origin_of("http://é.example/"),
            Some("http://xn--9ca.example".into())
        );
    }

    #[test]
    fn a_matched_app_names_its_app_id_and_profile_folder() {
        let _scope = crate::control_scope::ControlScope::isolated();
        let scratch = tempfile::tempdir().unwrap();
        write_shim_with(
            scratch.path(),
            "YouTube",
            "https://www.youtube.com/",
            &web_app_dir("Profile work", "_crx_ytapp"),
            Some("ytapp"),
            None,
        );
        write_shim(
            scratch.path(),
            "Notes",
            "https://notes.test/",
            &web_app_dir("Default", "_crx_2"),
        );
        let f = folder(scratch.path(), "Profile work");
        clear_injected_shims();
        let matched = matching(&f, "https://www.youtube.com/watch?v=1").unwrap();
        assert_eq!(matched.app_id.as_deref(), Some("ytapp"));
        assert_eq!(matched.profile_folder.as_deref(), Some("Profile work"));
        let notes = matching(&folder(scratch.path(), "Default"), "https://notes.test/x").unwrap();
        assert_eq!(notes.app_id.as_deref(), Some("2"));
        assert_eq!(notes.profile_folder.as_deref(), Some("Default"));
        clear_injected_shims();
    }

    #[test]
    fn links_are_captured_only_for_a_matching_app_outside_private_and_webkit() {
        let app = InstalledApp {
            name: "YouTube".into(),
            path: PathBuf::from("/Applications/YouTube.app"),
            app_id: Some("ytapp".into()),
            profile_folder: Some("Default".into()),
        };
        assert!(captures_link_for_app(true, false, false, false, Some(&app)));
        assert!(!captures_link_for_app(
            false,
            false,
            false,
            false,
            Some(&app)
        ));
        assert!(!captures_link_for_app(true, true, false, false, Some(&app)));
        assert!(!captures_link_for_app(true, false, true, false, Some(&app)));
        assert!(!captures_link_for_app(true, false, false, true, Some(&app)));
        assert!(!captures_link_for_app(true, false, false, false, None));
    }

    fn pending_link(profile: Option<&str>) -> crate::events_pump::PendingLink {
        crate::events_pump::PendingLink {
            window: ardia_state::WindowId::new("w"),
            opener: ardia_state::TabId::new("t"),
            opener_engine: None,
            profile: profile.map(ardia_state::ProfileId::new),
            container: None,
            disposition: "foreground_tab".into(),
            app_link: false,
        }
    }

    #[test]
    fn a_link_is_captured_only_in_the_profile_it_was_created_in() {
        let created_in = ardia_state::ProfileId::new("work");
        assert_eq!(
            captured_profile(&pending_link(Some("work")), &created_in),
            Some(created_in.clone()),
            "the child keeps the profile it was created in"
        );
        let moved_to = ardia_state::ProfileId::new("personal");
        assert_eq!(
            captured_profile(&pending_link(Some("work")), &moved_to),
            None,
            "an opener that moved to another profile never captures"
        );
        assert_eq!(
            captured_profile(&pending_link(None), &moved_to),
            Some(moved_to.clone()),
            "a child without a recorded profile follows the opener's"
        );
    }

    #[test]
    fn a_launch_for_a_loading_profile_waits_until_the_load_settles() {
        let _scope = crate::control_scope::ControlScope::isolated();
        let store = std::sync::Arc::new(ardia_state::BrowserStore::in_memory(
            ardia_ui::mock::fresh_state(),
            ardia_state::ids::IdGen::with_launch("installed-apps-profile-wait"),
        ));
        let mock: std::sync::Arc<dyn ardia_engine::BrowserEngine> =
            std::sync::Arc::new(ardia_engine::MockBrowserEngine::started());
        let app = AppCoordinator::new(
            store,
            mock,
            crate::coordinator::CoordinatorConfig::default(),
        );
        app.start();
        let work = app
            .dispatch_action(ardia_state::actions::Action::CreateProfile {
                name: "Work".into(),
                color: None,
                icon: None,
            })
            .unwrap()
            .profile
            .unwrap();
        assert!(app.engine_profile(&work).is_none(), "Work isn't loaded yet");
        app.bridge.lock().profile_waits.insert(work.clone(), 1);
        let ran = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let marked = ran.clone();
        app.when_profile_loaded(
            &work,
            Box::new(move |_: &AppCoordinator| {
                marked.store(true, std::sync::atomic::Ordering::SeqCst)
            }),
        );
        let ran_now = || ran.load(std::sync::atomic::Ordering::SeqCst);
        assert!(!ran_now(), "the launch waits for Work to load");
        app.wake_profile_load_waiters(&work);
        assert!(!ran_now(), "a load that is still out keeps it waiting");
        app.bridge.lock().profile_waits.remove(&work);
        app.wake_profile_load_waiters(&work);
        assert!(ran_now(), "the launch goes ahead once the load settles");
    }

    #[test]
    fn an_app_without_an_id_never_takes_the_link() {
        let _scope = crate::control_scope::ControlScope::isolated();
        let store = std::sync::Arc::new(ardia_state::BrowserStore::in_memory(
            ardia_ui::mock::fresh_state(),
            ardia_state::ids::IdGen::with_launch("installed-apps-noid"),
        ));
        let mock: std::sync::Arc<dyn ardia_engine::BrowserEngine> =
            std::sync::Arc::new(ardia_engine::MockBrowserEngine::started());
        let app = AppCoordinator::new(
            store,
            mock,
            crate::coordinator::CoordinatorConfig::default(),
        );
        app.start();
        let profile = app.store().snapshot().profile_order[0].clone();
        let idless = InstalledApp {
            name: "Notes".into(),
            path: PathBuf::from("/Applications/Notes.app"),
            app_id: None,
            profile_folder: None,
        };
        let took = app.open_link_in_installed_app(
            "https://notes.test/x",
            &idless,
            &profile,
            "links_opened_in_apps",
            |_| panic!("a launch that never started must not count as opened"),
            |_| panic!("a launch that never started must not run its fallback"),
        );
        assert!(!took, "the caller keeps the normal path");
    }
}
