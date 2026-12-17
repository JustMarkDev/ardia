use std::fs;
use std::os::fd::AsRawFd;
use std::os::unix::fs::MetadataExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};

pub(crate) struct Bound(PathBuf);

impl Drop for Bound {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

fn effective_uid() -> u32 {
    unsafe { libc::geteuid() }
}

pub(crate) fn private_dir(dir: &Path) -> Result<()> {
    let metadata =
        fs::symlink_metadata(dir).with_context(|| format!("couldn't read {}", dir.display()))?;
    if !metadata.is_dir() || metadata.uid() != effective_uid() || metadata.mode() & 0o077 != 0 {
        bail!(
            "{} must be a folder only this user can open (mode 0700); scripts/dev-hot makes one with mktemp -d",
            dir.display()
        );
    }
    Ok(())
}

pub(crate) fn patch_root(root: &Path, socket: &Path) -> Result<()> {
    use std::os::unix::fs::DirBuilderExt;
    let session = socket
        .parent()
        .with_context(|| format!("{} has no folder", socket.display()))?
        .canonicalize()?;
    if !root.exists() {
        let parent = root
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .with_context(|| format!("{} has no folder", root.display()))?
            .canonicalize()
            .with_context(|| format!("{}'s folder doesn't exist", root.display()))?;
        if !parent.starts_with(&session) {
            bail!(
                "{} must be inside {}, the socket's private folder, or Ardia refuses the patches staged there",
                root.display(),
                session.display()
            );
        }
    }
    match fs::DirBuilder::new().mode(0o700).create(root) {
        Ok(()) => {}
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
        Err(error) => {
            return Err(error).with_context(|| format!("couldn't make {}", root.display()));
        }
    }
    private_dir(root)?;
    if !root.canonicalize()?.starts_with(&session) {
        bail!(
            "{} must be inside {}, the socket's private folder, or Ardia refuses the patches staged there",
            root.display(),
            session.display()
        );
    }
    Ok(())
}

pub(crate) fn bind(socket: &Path) -> Result<(UnixListener, Bound)> {
    let dir = socket
        .parent()
        .filter(|dir| !dir.as_os_str().is_empty())
        .with_context(|| format!("{} has no folder", socket.display()))?;
    private_dir(dir)?;
    if fs::symlink_metadata(socket).is_ok() {
        bail!(
            "{} already exists; refusing to replace it",
            socket.display()
        );
    }
    let listener = UnixListener::bind(socket)
        .with_context(|| format!("couldn't listen on {}", socket.display()))?;
    Ok((listener, Bound(socket.to_path_buf())))
}

pub(crate) fn peer_is_this_user(stream: &UnixStream) -> bool {
    let mut uid = 0;
    let mut gid = 0;
    let found = unsafe { libc::getpeereid(stream.as_raw_fd(), &mut uid, &mut gid) } == 0;
    found && uid == effective_uid()
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::{DirBuilderExt, PermissionsExt};

    use super::*;

    fn private(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("hr-wave5-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::DirBuilder::new()
            .mode(0o700)
            .create(&dir)
            .expect("made");
        dir
    }

    #[test]
    fn the_socket_binds_only_in_a_private_folder_and_never_replaces_a_file() {
        let dir = private("bind");
        let socket = dir.join("hot.sock");
        let (_listener, bound) = bind(&socket).expect("binds");
        let client = UnixStream::connect(&socket).expect("connects");
        assert!(peer_is_this_user(&client));
        drop(bound);
        assert!(!socket.exists(), "the socket it bound is removed");
        let tokens = dir.join("dev-tokens.json");
        fs::write(&tokens, "{}").expect("written");
        assert!(bind(&tokens).is_err());
        assert_eq!(fs::read_to_string(&tokens).expect("kept"), "{}");
        let shared = dir.join("shared");
        fs::create_dir(&shared).expect("made");
        fs::set_permissions(&shared, fs::Permissions::from_mode(0o755)).expect("chmod");
        assert!(bind(&shared.join("hot.sock")).is_err());
        let linked = dir.join("linked");
        std::os::unix::fs::symlink(&dir, &linked).expect("linked");
        assert!(private_dir(&linked).is_err());
        fs::remove_dir_all(&dir).expect("cleaned");
    }

    #[test]
    fn the_default_patch_root_is_made_private_inside_the_socket_folder() {
        let dir = private("root");
        let socket = dir.join("hot.sock");
        let root = dir.join("patches");
        patch_root(&root, &socket).expect("made on a clean machine");
        assert_eq!(fs::metadata(&root).expect("exists").mode() & 0o777, 0o700);
        patch_root(&root, &socket).expect("reused");
        let elsewhere = private("elsewhere");
        assert!(patch_root(&elsewhere, &socket).is_err());
        let sibling = elsewhere.join("patches");
        assert!(patch_root(&sibling, &socket).is_err());
        assert!(!sibling.exists(), "a rejected root is never created");
        fs::remove_dir_all(&elsewhere).expect("cleaned");
        fs::remove_dir_all(&dir).expect("cleaned");
    }
}
