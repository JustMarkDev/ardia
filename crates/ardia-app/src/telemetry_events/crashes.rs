use std::path::{Path, PathBuf};

use ardia_platform::OsKind;
use ardia_telemetry::native_crash::{self, dump_folder};
use serde_json::{Map, Value, json};

use super::running_image_uuid;

pub fn crash_owner() -> ardia_telemetry::native_crash::Owner {
    let executable = std::env::current_exe()
        .ok()
        .and_then(|path| path.canonicalize().ok())
        .map(|path| path.to_string_lossy().into_owned())
        .unwrap_or_default();
    let bundle = executable
        .find(".app/Contents/")
        .map(|at| executable[..at + ".app".len()].to_owned())
        .unwrap_or_default();
    let info = std::fs::read(format!("{bundle}/Contents/Info.plist")).unwrap_or_default();
    let plist = String::from_utf8_lossy(&info);
    let helpers_dir = format!(
        "{bundle}/Contents/Frameworks/Chromium Framework.framework/Versions/Current/Helpers"
    );
    let helpers = std::fs::read_dir(&helpers_dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().to_string_lossy().into_owned();
            let stem = name.strip_suffix(".app")?.to_owned();
            let plist = std::fs::read(entry.path().join("Contents/Info.plist")).unwrap_or_default();
            Some((
                stem,
                plist_string(&String::from_utf8_lossy(&plist), "CFBundleIdentifier"),
            ))
        })
        .collect();
    ardia_telemetry::native_crash::Owner {
        executable,
        bundle,
        bundle_id: plist_string(&plist, "CFBundleIdentifier").unwrap_or_default(),
        executable_uuid: running_image_uuid(),
        helpers,
    }
}

pub fn plist_string(plist: &str, key: &str) -> Option<String> {
    let at = plist.find(&format!("<key>{key}</key>"))?;
    let rest = &plist[at..];
    let open = rest.find("<string>")? + "<string>".len();
    let close = rest[open..].find("</string>")?;
    Some(rest[open..open + close].trim().to_owned()).filter(|s| !s.is_empty())
}

fn own_database(os: OsKind) -> Option<PathBuf> {
    let profile = super::coordinator()?.config().crash_profile.clone()?;
    let dump_location = std::env::var_os("BREAKPAD_DUMP_LOCATION")
        .filter(|chosen| !chosen.is_empty())
        .map(PathBuf::from);
    crash_database(os, &profile, dump_location.as_deref())
}

pub fn crash_database(os: OsKind, profile: &Path, dump_location: Option<&Path>) -> Option<PathBuf> {
    match os {
        OsKind::Mac => None,
        OsKind::Linux => {
            dump_folder::linux_database(profile, dump_location, crate::cli::same_folder)
        }
        OsKind::Windows => dump_folder::windows_database(profile, dump_location),
    }
}

pub fn note_this_run(data_dir: &Path) {
    if let Some(started) = super::process_start_ms() {
        let ran = native_crash::Ran {
            version: Some(crate::cli::current_app_version()),
            build: crate::updater::running_build(),
        };
        native_crash::note_run(data_dir, std::process::id(), started, &ran);
    }
}

pub fn note_still_running() {
    if OsKind::current().is_mac()
        && let Some(client) = ardia_telemetry::client()
        && let Some(started) = super::process_start_ms()
    {
        let (pid, now) = (std::process::id(), std::time::SystemTime::now());
        native_crash::note_still_running(client.data_dir(), pid, started, now);
    }
}

pub fn note_when_dumps_can_be_trusted() {
    let os = OsKind::current();
    if os.is_windows()
        && let Some(client) = ardia_telemetry::client()
    {
        native_crash::trust_dumps_from_now_on(&client, own_database(os).as_deref());
    }
}

pub fn report_native_crashes() {
    note_still_running();
    note_when_dumps_can_be_trusted();
    let Some(client) = ardia_telemetry::client() else {
        return;
    };
    let consent = crate::counted::token();
    let os = OsKind::current();
    if !os.is_mac() {
        if let Some(database) = own_database(os) {
            native_crash::report_new_dumps(&client, &database, consent.as_ref(), &crash_context);
        }
        return;
    }
    let Some(dir) = native_crash::reports_dir() else {
        return;
    };
    let owner = crash_owner();
    if owner.bundle.is_empty() {
        return;
    }
    native_crash::report_new(&client, &owner, &dir, consent.as_ref(), &crash_context);
}

pub fn crash_context(report: &ardia_telemetry::native_crash::Report) -> Map<String, Value> {
    Map::from_iter([(
        crate::webui_pages::CRASH_FIELD.to_owned(),
        json!(crate::webui_pages::crash_pages(report.time.round() as i64)),
    )])
}
