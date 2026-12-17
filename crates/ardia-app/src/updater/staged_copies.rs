use std::path::{Path, PathBuf};

use super::skip::ProbeStatus;

const DEPTH: usize = 4;

#[cfg(test)]
thread_local! {
    static TEST_ROOT: std::cell::RefCell<Option<PathBuf>> = const { std::cell::RefCell::new(None) };
}

#[cfg(test)]
pub fn under_for_test(root: PathBuf) {
    TEST_ROOT.with(|slot| *slot.borrow_mut() = Some(root));
}

#[derive(Clone)]
pub(super) struct ProbeTarget {
    test_root: Option<PathBuf>,
    bundle: Option<String>,
    home: Option<std::ffi::OsString>,
}

pub(super) fn capture_target() -> ProbeTarget {
    #[cfg(test)]
    let test_root = TEST_ROOT.with(|slot| slot.borrow().clone());
    #[cfg(not(test))]
    let test_root = None;
    ProbeTarget {
        test_root,
        bundle: super::platform::info_string("CFBundleIdentifier"),
        home: std::env::var_os("HOME").filter(|home| !home.is_empty()),
    }
}

enum Root {
    NoUpdater,
    Unknown,
    At(PathBuf),
}

fn root(target: &ProbeTarget) -> Root {
    if let Some(root) = &target.test_root {
        return Root::At(root.clone());
    }
    let Some(bundle) = target.bundle.as_deref() else {
        return Root::NoUpdater;
    };
    if installs_as_another_user() {
        return Root::Unknown;
    }
    let Some(home) = &target.home else {
        return Root::Unknown;
    };
    Root::At(
        PathBuf::from(home)
            .join("Library/Caches")
            .join(cache_name(bundle))
            .join("org.sparkle-project.Sparkle/Installation"),
    )
}

fn cache_name(bundle: &str) -> String {
    if bundle.ends_with(".app") || bundle.ends_with(".APP") {
        format!("{bundle}.sparkle")
    } else {
        bundle.to_owned()
    }
}

fn installs_as_another_user() -> bool {
    let Ok(exe) = std::env::current_exe() else {
        return true;
    };
    let Some(app) = exe
        .ancestors()
        .find(|folder| folder.extension().is_some_and(|ext| ext == "app"))
    else {
        return false;
    };
    let Some(parent) = app.parent() else {
        return true;
    };
    !writable(parent) || !writable(app)
}

#[cfg(unix)]
fn writable(folder: &Path) -> bool {
    use std::os::unix::ffi::OsStrExt;
    let Ok(path) = std::ffi::CString::new(folder.as_os_str().as_bytes()) else {
        return false;
    };
    unsafe { libc::access(path.as_ptr(), libc::W_OK) == 0 }
}

#[cfg(not(unix))]
fn writable(_: &Path) -> bool {
    true
}

#[cfg(target_os = "macos")]
fn bundle_version(app: &Path) -> Option<String> {
    use objc2::rc::{Retained, autoreleasepool};
    use objc2::{class, msg_send};
    use objc2_foundation::NSString;

    let plist = app.join("Contents/Info.plist");
    let text = plist.to_str()?;
    autoreleasepool(|_| {
        let path = NSString::from_str(text);
        let dict: Option<Retained<objc2::runtime::AnyObject>> =
            unsafe { msg_send![class!(NSDictionary), dictionaryWithContentsOfFile: &*path] };
        let dict = dict?;
        let key = NSString::from_str("CFBundleVersion");
        let value: Option<Retained<objc2::runtime::AnyObject>> =
            unsafe { msg_send![&*dict, objectForKey: &*key] };
        let version = value?.downcast::<NSString>().ok()?;
        Some(version.to_string())
    })
}

#[cfg(not(target_os = "macos"))]
fn bundle_version(app: &Path) -> Option<String> {
    let text = std::fs::read_to_string(app.join("Contents/Info.plist")).ok()?;
    let after_key = text.split_once("<key>CFBundleVersion</key>")?.1;
    let after_start = after_key.split_once("<string>")?.1;
    let version = after_start.split_once("</string>")?.0;
    (!version.is_empty()).then(|| version.to_owned())
}

pub(super) fn probe(target: &ProbeTarget, expected_build: &str) -> ProbeStatus {
    match root(target) {
        Root::NoUpdater => ProbeStatus::Absent,
        Root::Unknown => ProbeStatus::Unreadable,
        Root::At(root) => match present_under(&root, expected_build) {
            Some(false) => ProbeStatus::Absent,
            Some(true) | None => ProbeStatus::Present,
        },
    }
}

pub fn present_under(root: &Path, expected_build: &str) -> Option<bool> {
    match std::fs::symlink_metadata(root) {
        Err(problem) if problem.kind() == std::io::ErrorKind::NotFound => Some(false),
        Err(_) => None,
        Ok(meta) if !meta.is_dir() => None,
        Ok(_) => app_inside(root, DEPTH, expected_build),
    }
}

fn app_inside(folder: &Path, depth: usize, expected_build: &str) -> Option<bool> {
    let entries = match std::fs::read_dir(folder) {
        Err(problem) if problem.kind() == std::io::ErrorKind::NotFound => return Some(false),
        Err(_) => return None,
        Ok(entries) => entries,
    };
    let mut blind = false;
    for entry in entries {
        let Ok(entry) = entry else {
            blind = true;
            continue;
        };
        let Ok(kind) = entry.file_type() else {
            blind = true;
            continue;
        };
        if !kind.is_dir() {
            continue;
        }
        let path = entry.path();
        if path.extension().is_some_and(|extension| extension == "app") {
            match bundle_version(&path) {
                Some(version) if version == expected_build => return Some(true),
                Some(_) => continue,
                None => {
                    blind = true;
                    continue;
                }
            }
        }
        if depth > 1 {
            match app_inside(&path, depth - 1, expected_build) {
                Some(true) => return Some(true),
                None => blind = true,
                Some(false) => {}
            }
        }
    }
    (!blind).then_some(false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn a_staged_copy_is_found_until_sparkle_removes_it() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("Installation");
        let has = |v| present_under(&root, v);
        assert_eq!(has("100"), Some(false));
        let copy = root.join("abc/1/Ardia.app");
        fs::create_dir_all(copy.join("Contents")).unwrap();
        let plist = "<?xml version=\"1.0\" encoding=\"UTF-8\"?><plist version=\"1.0\"><dict>\
                     <key>CFBundleVersion</key><string>100</string></dict></plist>";
        fs::write(copy.join("Contents/Info.plist"), plist).unwrap();
        assert_eq!((has("100"), has("200")), (Some(true), Some(false)));
        fs::remove_file(copy.join("Contents/Info.plist")).unwrap();
        assert_eq!(has("100"), None);
        fs::remove_dir_all(root.join("abc")).unwrap();
        assert_eq!(has("100"), Some(false));
        fs::write(root.join("note.app"), b"").unwrap();
        assert_eq!(has("100"), Some(false));
        fs::remove_dir_all(&root).unwrap();
        fs::write(&root, b"").unwrap();
        assert_eq!(has("100"), None);
    }
}
