use std::collections::HashSet;
use std::io::Read;
use std::path::{Path, PathBuf};

use crate::vault;

const DROPBOX_INFO_LIMIT: u64 = 64 * 1024;
const MAX_CANDIDATE_PATH_BYTES: usize = 4096;

pub(crate) fn pick_default_sync_folder<F>(roots: &[PathBuf], has_sync_data: F) -> Option<PathBuf>
where
    F: Fn(&Path) -> bool,
{
    let mut existing_folder: Option<PathBuf> = None;
    let mut fallback: Option<PathBuf> = None;
    let mut seen: HashSet<String> = HashSet::new();
    for root in roots {
        if !root.is_absolute() || !vault::is_dir(root) {
            continue;
        }
        let target = root.join(vault::FOLDER_NAME);
        let dedup = normalized_dedup_key(&target);
        if !seen.insert(dedup) {
            continue;
        }
        if vault::is_dir(&target) && has_sync_data(&target) {
            return Some(target);
        }
        let legacy = root.join(vault::LEGACY_FOLDER_NAME);
        if !target.exists() && vault::is_dir(&legacy) && has_sync_data(&legacy) {
            return Some(legacy);
        }
        if existing_folder.is_none() && vault::is_dir(&target) {
            existing_folder = Some(target.clone());
        }
        if fallback.is_none() {
            fallback = Some(target);
        }
    }
    existing_folder.or(fallback)
}

pub(crate) fn parse_dropbox_info_roots(bytes: &[u8]) -> Vec<PathBuf> {
    if bytes.len() as u64 > DROPBOX_INFO_LIMIT {
        return Vec::new();
    }
    let Ok(value) = serde_json::from_slice::<serde_json::Value>(bytes) else {
        return Vec::new();
    };
    let Some(object) = value.as_object() else {
        return Vec::new();
    };
    let mut roots = Vec::new();
    for account in ["personal", "business"] {
        if let Some(raw) = object
            .get(account)
            .and_then(|entry| entry.get("path"))
            .and_then(serde_json::Value::as_str)
            && let Some(path) = validated_cloud_root(raw)
        {
            roots.push(path);
        }
    }
    roots
}

pub(crate) fn read_dropbox_info_roots(info_path: &Path) -> Vec<PathBuf> {
    let Ok(meta) = std::fs::symlink_metadata(info_path) else {
        return Vec::new();
    };
    if !meta.file_type().is_file() || meta.len() > DROPBOX_INFO_LIMIT {
        return Vec::new();
    }
    let Ok(file) = std::fs::File::open(info_path) else {
        return Vec::new();
    };
    let mut bytes = Vec::new();
    if file
        .take(DROPBOX_INFO_LIMIT + 1)
        .read_to_end(&mut bytes)
        .is_err()
        || bytes.len() as u64 > DROPBOX_INFO_LIMIT
    {
        return Vec::new();
    }
    parse_dropbox_info_roots(&bytes)
}

pub(crate) fn google_drive_mount_candidates(raw: &str) -> Vec<PathBuf> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.len() > MAX_CANDIDATE_PATH_BYTES
        || trimmed.bytes().any(|b| b < 0x20)
    {
        return Vec::new();
    }
    let bytes = trimmed.as_bytes();
    if bytes[0].is_ascii_alphabetic()
        && matches!(&bytes[1..], [] | [b':'] | [b':', b'\\'] | [b':', b'/'])
    {
        let letter = (bytes[0] as char).to_ascii_uppercase();
        return vec![PathBuf::from(format!("{letter}:\\My Drive"))];
    }
    let Some(path) = validated_cloud_root(trimmed) else {
        return Vec::new();
    };
    let is_my_drive = path
        .file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| name.eq_ignore_ascii_case("My Drive"));
    if is_my_drive {
        vec![path]
    } else {
        vec![path.join("My Drive"), path]
    }
}

pub(crate) fn validated_cloud_root(raw: &str) -> Option<PathBuf> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.len() > MAX_CANDIDATE_PATH_BYTES
        || trimmed.bytes().any(|b| b < 0x20)
    {
        return None;
    }
    let path = PathBuf::from(trimmed);
    (path.is_absolute()
        && !path
            .components()
            .any(|c| matches!(c, std::path::Component::ParentDir)))
    .then_some(path)
}

fn normalized_dedup_key(path: &Path) -> String {
    let text = path.to_string_lossy();
    if cfg!(windows) {
        text.replace('/', "\\")
            .trim_end_matches('\\')
            .to_lowercase()
    } else {
        text.trim_end_matches('/').to_owned()
    }
}

#[cfg(windows)]
pub(crate) fn discover_windows_candidates() -> Vec<PathBuf> {
    let mut candidates = Vec::new();
    let mut push = |raw: PathBuf| {
        if let Some(valid) = validated_cloud_root(&raw.to_string_lossy()) {
            candidates.push(valid);
        }
    };

    if let Ok(accounts) =
        windows_registry::CURRENT_USER.open(r"Software\Microsoft\OneDrive\Accounts")
        && let Ok(subkeys) = accounts.keys()
    {
        let mut names: Vec<String> = subkeys.collect();
        names.sort_by(|a, b| {
            let a_personal = a.eq_ignore_ascii_case("Personal");
            let b_personal = b.eq_ignore_ascii_case("Personal");
            b_personal.cmp(&a_personal).then_with(|| a.cmp(b))
        });
        for account in names {
            if let Ok(key) = accounts.open(&account)
                && let Ok(folder) = key.get_string("UserFolder")
            {
                push(PathBuf::from(folder));
            }
        }
    }
    if let Some(skydrive) = known_folder(&windows_sys::Win32::UI::Shell::FOLDERID_SkyDrive) {
        push(skydrive);
    }

    if let Ok(key) =
        windows_registry::CURRENT_USER.open(r"Software\Apple Inc.\Internet Services\iCloudDrive")
        && let Ok(folder) = key.get_string("Path")
    {
        push(PathBuf::from(folder));
    }
    let mut drivefs_found = false;
    let mut drivefs_configured = false;
    for (hive, subkey, value) in [
        (
            windows_registry::LOCAL_MACHINE,
            r"Software\Policies\Google\DriveFS",
            "DefaultMountPoint",
        ),
        (
            windows_registry::CURRENT_USER,
            r"Software\Google\DriveFS",
            "DefaultMountPoint",
        ),
        (
            windows_registry::LOCAL_MACHINE,
            r"Software\Google\DriveFS",
            "DefaultMountPoint",
        ),
        (
            windows_registry::CURRENT_USER,
            r"Software\Google\DriveFS\Share",
            "MountPoint",
        ),
    ] {
        if let Ok(key) = hive.open(subkey) {
            drivefs_found = true;
            if let Ok(mount) = key.get_string(value) {
                for root in google_drive_mount_candidates(&mount) {
                    if vault::is_dir(&root) {
                        drivefs_configured = true;
                        push(root);
                    }
                }
            }
        }
    }
    if drivefs_found && !drivefs_configured {
        let default_mount = PathBuf::from(r"G:\My Drive");
        if vault::is_dir(&default_mount) {
            push(default_mount);
        }
    }
    if let Some(profile) = known_folder(&windows_sys::Win32::UI::Shell::FOLDERID_Profile) {
        for name in ["iCloudDrive", "Dropbox", "Google Drive"] {
            let dir = profile.join(name);
            if name == "Google Drive" {
                let my_drive = dir.join("My Drive");
                if vault::is_dir(&my_drive) {
                    push(my_drive);
                }
            }
            if vault::is_dir(&dir) {
                push(dir);
            }
        }
    }
    for folder_id in [
        &windows_sys::Win32::UI::Shell::FOLDERID_RoamingAppData,
        &windows_sys::Win32::UI::Shell::FOLDERID_LocalAppData,
    ] {
        if let Some(app_data) = known_folder(folder_id) {
            for root in read_dropbox_info_roots(&app_data.join("Dropbox").join("info.json")) {
                push(root);
            }
        }
    }
    candidates
}

#[cfg(windows)]
fn known_folder(id: &windows_sys::core::GUID) -> Option<PathBuf> {
    use std::ffi::OsString;
    use std::os::windows::ffi::OsStringExt;
    use windows_sys::Win32::System::Com::CoTaskMemFree;
    use windows_sys::Win32::UI::Shell::SHGetKnownFolderPath;

    let mut raw: windows_sys::core::PWSTR = std::ptr::null_mut();
    let hr = unsafe { SHGetKnownFolderPath(id, 0, std::ptr::null_mut(), &mut raw) };
    if hr < 0 || raw.is_null() {
        return None;
    }
    let path = unsafe {
        let mut len = 0usize;
        while *raw.add(len) != 0 && len < MAX_CANDIDATE_PATH_BYTES {
            len += 1;
        }
        let slice = std::slice::from_raw_parts(raw, len);
        let value = PathBuf::from(OsString::from_wide(slice));
        CoTaskMemFree(raw.cast());
        value
    };
    (!path.as_os_str().is_empty()).then_some(path)
}

#[cfg(windows)]
pub(crate) fn default_windows_sync_folder() -> Option<PathBuf> {
    let candidates = discover_windows_candidates();
    pick_default_sync_folder(&candidates, vault::has_sync_data)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dropbox_info_parser_bounds_size_and_rejects_traversal_and_control_bytes() {
        let tmp = tempfile::tempdir().unwrap();
        let (onedrive, icloud, missing) = (
            tmp.path().join("OneDrive"),
            tmp.path().join("iCloudDrive"),
            tmp.path().join("Missing"),
        );
        std::fs::create_dir_all(onedrive.join(vault::FOLDER_NAME)).unwrap();
        std::fs::create_dir_all(icloud.join(vault::FOLDER_NAME)).unwrap();
        let expected = icloud.join(vault::FOLDER_NAME);
        assert_eq!(
            pick_default_sync_folder(&[missing, onedrive.clone(), icloud], |p| p == expected),
            Some(expected)
        );
        assert_eq!(
            pick_default_sync_folder(std::slice::from_ref(&onedrive), |_| false),
            Some(onedrive.join(vault::FOLDER_NAME))
        );

        let good = tmp.path().join("Dropbox");
        let json = serde_json::json!({
            "personal": { "path": good.to_string_lossy() },
            "business": { "path": "../escape" }
        });
        assert_eq!(
            parse_dropbox_info_roots(json.to_string().as_bytes()),
            vec![good]
        );
        assert!(parse_dropbox_info_roots(br#"{"personal":{"path":"/tmp/a/../b"}}"#).is_empty());
        assert!(
            parse_dropbox_info_roots(b"{\"personal\":{\"path\":\"/tmp/bad\\u0007\"}}").is_empty()
        );
        let oversized = vec![b' '; (DROPBOX_INFO_LIMIT + 10) as usize];
        assert!(parse_dropbox_info_roots(&oversized).is_empty());
        let info_file = tmp.path().join("info.json");
        std::fs::write(&info_file, &oversized).unwrap();
        assert!(read_dropbox_info_roots(&info_file).is_empty());

        assert_eq!(
            google_drive_mount_candidates("g"),
            vec![PathBuf::from(r"G:\My Drive")]
        );
        assert_eq!(
            google_drive_mount_candidates("H:\\"),
            vec![PathBuf::from(r"H:\My Drive")]
        );
        let gdrive = tmp.path().join("GoogleDrive");
        assert_eq!(
            google_drive_mount_candidates(&gdrive.to_string_lossy()),
            vec![gdrive.join("My Drive"), gdrive.clone()]
        );
        assert_eq!(
            google_drive_mount_candidates(&gdrive.join("My Drive").to_string_lossy()),
            vec![gdrive.join("My Drive")]
        );
        assert!(google_drive_mount_candidates("../escape").is_empty());
        assert!(google_drive_mount_candidates("G\x07").is_empty());
    }
}
