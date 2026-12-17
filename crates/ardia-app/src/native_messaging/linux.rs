use super::{HOSTS_DIR, Probe, host_name_is_valid, is_usable, read_capped_with, sync_manifests};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

#[cfg(target_os = "linux")]
pub(super) mod watch;

pub(super) fn open_private_folder(path: &Path) -> std::io::Result<std::fs::File> {
    use std::io::{Error, ErrorKind};
    use std::os::fd::{AsRawFd, FromRawFd};
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::MetadataExt;
    use std::path::Component;

    let absolute = std::path::absolute(path)?;
    let mut components = absolute.components();
    if components.next() != Some(Component::RootDir) {
        return Err(Error::new(
            ErrorKind::InvalidInput,
            "expected an absolute path",
        ));
    }
    let uid = unsafe { libc::geteuid() };
    let mut dir = std::fs::File::open("/")?;
    for component in components {
        let meta = dir.metadata()?;
        let sticky_root = meta.uid() == 0 && meta.mode() & 0o1000 != 0;
        if (meta.uid() != uid && meta.uid() != 0) || (!sticky_root && meta.mode() & 0o022 != 0) {
            return Err(Error::new(
                ErrorKind::PermissionDenied,
                "unsafe parent directory",
            ));
        }
        let name = match component {
            Component::Normal(name) => name,
            Component::ParentDir => std::ffi::OsStr::new(".."),
            _ => {
                return Err(Error::new(
                    ErrorKind::InvalidInput,
                    "unexpected path component",
                ));
            }
        };
        let name = std::ffi::CString::new(name.as_bytes())?;
        let open = || unsafe {
            libc::openat(
                dir.as_raw_fd(),
                name.as_ptr(),
                libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC,
            )
        };
        let mut fd = open();
        if fd < 0 && Error::last_os_error().kind() == ErrorKind::NotFound {
            let made = unsafe { libc::mkdirat(dir.as_raw_fd(), name.as_ptr(), 0o700) };
            if made < 0 && Error::last_os_error().kind() != ErrorKind::AlreadyExists {
                return Err(Error::last_os_error());
            }
            fd = open();
        }
        if fd < 0 {
            return Err(Error::last_os_error());
        }
        dir = unsafe { std::fs::File::from_raw_fd(fd) };
    }
    let meta = dir.metadata()?;
    if meta.uid() != uid || meta.mode() & 0o022 != 0 {
        return Err(Error::new(
            ErrorKind::PermissionDenied,
            "unsafe native messaging directory",
        ));
    }
    Ok(dir)
}

#[cfg(target_os = "linux")]
impl super::TargetDirectory {
    pub(super) fn open(
        target_dir: &Path,
        hosts: &BTreeMap<String, Vec<u8>>,
        unusable: usize,
    ) -> Result<Self, Probe> {
        use std::os::fd::AsRawFd;
        let dir_fd = open_private_folder(target_dir).map_err(|error| {
            log::warn!("Couldn't open Ardia's native messaging directory: {error}");
            Probe {
                found: hosts.len(),
                missing: hosts.len(),
                unusable,
                ..Probe::default()
            }
        })?;
        Ok(Self {
            path: PathBuf::from(format!("/proc/self/fd/{}", dir_fd.as_raw_fd())),
            _dir_fd: dir_fd,
        })
    }
}

pub(super) fn linux_config_root(
    mut environment: impl FnMut(&str) -> Option<std::ffi::OsString>,
) -> Option<PathBuf> {
    ["CHROME_CONFIG_HOME", "XDG_CONFIG_HOME"]
        .into_iter()
        .find_map(|name| {
            environment(name)
                .map(PathBuf::from)
                .filter(|path| path.is_absolute())
        })
        .or_else(|| environment("HOME").map(|home| PathBuf::from(home).join(".config")))
        .filter(|root| root.is_absolute())
}

pub(super) fn sync_linux_hosts(user_data_dir: &Path, config_root: Option<&Path>) -> Probe {
    let mut hosts = BTreeMap::new();
    let mut unreadable = BTreeSet::new();
    let mut unusable = 0;
    let Some(config_root) = config_root else {
        return Probe::default();
    };
    let chromium = config_root.join("chromium").join(HOSTS_DIR);
    let chrome = config_root.join("google-chrome").join(HOSTS_DIR);
    match std::fs::read_dir(&chromium) {
        Ok(entries) => {
            for entry in entries {
                let entry = match entry {
                    Ok(entry) => entry,
                    Err(error) => {
                        log::warn!("Couldn't list Chromium's native messaging hosts: {error}");
                        return Probe::default();
                    }
                };
                let filename = entry.file_name();
                let Some(name) = filename
                    .to_str()
                    .and_then(|name| name.strip_suffix(".json"))
                else {
                    continue;
                };
                if !host_name_is_valid(name) || chrome.join(&filename).exists() {
                    continue;
                }
                let path = entry.path();
                match read_capped_with(&path, true) {
                    Ok(Some(bytes))
                        if serde_json::from_slice(&bytes)
                            .is_ok_and(|manifest| is_usable(&manifest, name)) =>
                    {
                        hosts.insert(name.to_owned(), bytes);
                    }
                    Ok(_) => unusable += 1,
                    Err(error)
                        if error.kind() == std::io::ErrorKind::NotFound
                            && std::fs::symlink_metadata(&path).is_err_and(|metadata_error| {
                                metadata_error.kind() == std::io::ErrorKind::NotFound
                            }) => {}
                    Err(_) => {
                        unreadable.insert(name.to_owned());
                        unusable += 1;
                    }
                }
            }
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            let dangling_link = chromium
                .ancestors()
                .take_while(|path| *path != config_root)
                .any(|path| {
                    std::fs::symlink_metadata(path).is_ok_and(|meta| meta.is_symlink())
                        && std::fs::metadata(path)
                            .is_err_and(|error| error.kind() == std::io::ErrorKind::NotFound)
                });
            if !config_root.is_dir() || dangling_link {
                return Probe::default();
            }
        }
        Err(error) => {
            log::warn!("Couldn't read Chromium's native messaging hosts: {error}");
            return Probe::default();
        }
    }
    sync_manifests(user_data_dir, hosts, unusable, &unreadable, None).0
}
