pub(super) use crate::platform::program_layout::{USES_BROWSER_LAUNCHER, program_dirs};
pub use imp::*;

use super::Swapped;

#[cfg(unix)]
pub(super) mod ardia_launcher;

#[cfg(any(windows, test))]
pub mod cmd {
    use std::io::{self, Read};
    use std::time::Duration;

    pub const LAUNCHER_LIMIT: usize = 8192;
    pub(super) static LAUNCHER_IO: parking_lot::RwLock<()> = parking_lot::RwLock::new(());

    pub fn read_bytes<R: Read>(
        mut open: impl FnMut() -> io::Result<(R, u64)>,
        mut pause: impl FnMut(Duration),
    ) -> io::Result<Vec<u8>> {
        let mut delays = [1, 2, 4, 8, 16, 32].into_iter();
        loop {
            let snapshot = LAUNCHER_IO.read();
            let result = open().and_then(|(reader, length)| {
                let mut bytes = Vec::with_capacity(LAUNCHER_LIMIT + 1);
                reader
                    .take(LAUNCHER_LIMIT as u64 + 1)
                    .read_to_end(&mut bytes)?;
                if bytes.len() > LAUNCHER_LIMIT {
                    return Err(io::ErrorKind::FileTooLarge.into());
                }
                Ok((bytes.len() as u64 == length).then_some(bytes))
            });
            drop(snapshot);
            let conflict = match result {
                Ok(Some(bytes)) => return Ok(bytes),
                Ok(None) => io::Error::other("launcher length changed while reading"),
                Err(error)
                    if matches!(error.raw_os_error(), Some(32 | 6800))
                        || error.kind() == io::ErrorKind::PermissionDenied =>
                {
                    error
                }
                Err(error) => return Err(error),
            };
            let Some(delay) = delays.next() else {
                return Err(conflict);
            };
            pause(Duration::from_millis(delay));
        }
    }

    pub const MARKER: &str = "@set \"ARDIA_LAUNCHER=";
    const VERSION_FIRST: &str = "0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz";
    const VERSION_REST: &str = "._+-";
    const UNSAFE: [char; 8] = ['%', '"', '^', '&', '|', '<', '>', '!'];

    pub fn safe_piece(text: &str) -> bool {
        !text.is_empty()
            && text != "."
            && text != ".."
            && text
                .chars()
                .all(|c| c.is_ascii() && !c.is_ascii_control() && !UNSAFE.contains(&c))
            && !text.contains(['/', '\\', ':'])
    }

    pub fn launchable(relative: &str) -> bool {
        relative.split('/').all(safe_piece)
    }

    pub fn is_version(text: &str) -> bool {
        let mut chars = text.chars();
        chars.next().is_some_and(|c| VERSION_FIRST.contains(c))
            && chars.all(|c| VERSION_FIRST.contains(c) || VERSION_REST.contains(c))
    }

    const VERSION_CHARACTERS: &str =
        "0 1 2 3 4 5 6 7 8 9 a b c d e f g h i j k l m n o p q r s t u v w x y z . _ + -";
    const NOT_FIRST: &str = ". _ + -";

    pub fn climb(bin: &str, store: &str) -> Option<String> {
        let bin: Vec<&str> = bin.split('/').filter(|part| !part.is_empty()).collect();
        let store: Vec<&str> = store.split('/').filter(|part| !part.is_empty()).collect();
        let shared = bin
            .iter()
            .zip(&store)
            .take_while(|(here, there)| here.to_lowercase() == there.to_lowercase())
            .count();
        if shared == 0 {
            return None;
        }
        let down = &store[shared..];
        if !down.iter().all(|part| safe_piece(part)) {
            return None;
        }
        let steps: Vec<&str> = std::iter::repeat_n("..", bin.len() - shared)
            .chain(down.iter().copied())
            .collect();
        Some(steps.iter().map(|step| format!("{step}\\")).collect())
    }

    pub fn text(owner: &str, current: &str, rest: &str, climb: &str) -> Option<String> {
        let pieces: Vec<&str> = rest.split('/').collect();
        if !safe_piece(owner) || !pieces.iter().all(|piece| safe_piece(piece)) {
            return None;
        }
        let marker = format!("{owner}/{current}/{rest}");
        let program = pieces.join("\\");
        let plugin = format!("%~dp0{climb}{owner}");
        let pointer = format!("{plugin}\\{current}");
        Some(format!(
            "@setlocal DisableDelayedExpansion\r\n\
             {MARKER}{marker}\"\r\n\
             @set \"ARDIA_VERSION=\"\r\n\
             @set /p ARDIA_VERSION=<\"{pointer}\"\r\n\
             @if not defined ARDIA_VERSION exit /b 1\r\n\
             @setlocal EnableDelayedExpansion\r\n\
             @set \"ARDIA_REST=#!ARDIA_VERSION!\"\r\n\
             @for %%c in ({VERSION_CHARACTERS}) do @set \"ARDIA_REST=!ARDIA_REST:%%c=!\"\r\n\
             @if not \"!ARDIA_REST!\"==\"#\" exit /b 1\r\n\
             @for %%c in ({NOT_FIRST}) do @if \"!ARDIA_VERSION:~0,1!\"==\"%%c\" exit /b 1\r\n\
             @endlocal\r\n\
             @\"{plugin}\\%ARDIA_VERSION%\\{program}\" %*\r\n"
        ))
    }

    pub fn shadowing_extensions(listed: &str) -> Vec<String> {
        let listed = if listed.trim().is_empty() {
            ".COM;.EXE;.BAT;.CMD;.VBS;.VBE;.JS;.JSE;.WSF;.WSH;.MSC"
        } else {
            listed
        };
        let mut extensions: Vec<String> = listed
            .split(';')
            .map(str::trim)
            .filter(|extension| {
                extension.starts_with('.')
                    && extension.len() > 1
                    && !extension.eq_ignore_ascii_case(".cmd")
                    && safe_piece(&extension[1..])
            })
            .map(str::to_ascii_lowercase)
            .collect();
        if !extensions.iter().any(|extension| extension == ".ps1") {
            extensions.push(".ps1".to_owned());
        }
        extensions
    }

    pub fn marker_of(text: &str) -> Option<&str> {
        text.lines()
            .find_map(|line| line.strip_prefix(MARKER))?
            .strip_suffix('"')
    }
}

#[cfg(unix)]
mod imp {
    use std::fs::{File, Metadata};
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::MetadataExt;
    use std::path::{Path, PathBuf};

    const SYSTEM_DIRS: [&str; 6] = [
        "/usr/bin",
        "/bin",
        "/usr/sbin",
        "/sbin",
        "/opt/homebrew/bin",
        "/usr/local/bin",
    ];

    fn me() -> u32 {
        unsafe { libc::geteuid() }
    }

    pub fn system_dirs() -> Vec<PathBuf> {
        SYSTEM_DIRS.iter().map(PathBuf::from).collect()
    }

    pub fn path_bytes(path: &Path) -> Vec<u8> {
        path.as_os_str().as_bytes().to_vec()
    }

    pub fn private_folder(path: &Path) -> bool {
        std::fs::symlink_metadata(path)
            .is_ok_and(|meta| meta.is_dir() && meta.uid() == me() && meta.mode() & 0o022 == 0)
    }

    pub fn owned_folder(path: &Path) -> bool {
        std::fs::metadata(path).is_ok_and(|meta| meta.is_dir() && meta.uid() == me())
    }

    pub fn others_can_write(path: &Path) -> bool {
        std::fs::metadata(path).map_or(true, |meta| meta.mode() & 0o022 != 0)
    }

    pub fn trusted_ancestor(path: &Path) -> bool {
        std::fs::metadata(path).is_ok_and(|meta| {
            meta.is_dir()
                && (meta.uid() == me() || meta.uid() == 0)
                && (meta.mode() & 0o022 == 0 || meta.mode() & 0o1000 != 0)
        })
    }

    pub fn launcher_file(name: &str) -> String {
        name.to_owned()
    }

    pub fn program_of(file: &str) -> Option<String> {
        Some(file.to_owned())
    }

    pub fn read_launcher(entry: &Path, _store: &Path) -> Option<Vec<u8>> {
        if !std::fs::symlink_metadata(entry)
            .ok()?
            .file_type()
            .is_symlink()
        {
            return None;
        }
        std::fs::read_link(entry)
            .ok()
            .map(|target| target.as_os_str().as_bytes().to_vec())
    }

    pub fn write_launcher(entry: &Path, target: &[u8], _store: &Path) -> bool {
        std::os::unix::fs::symlink(std::ffi::OsStr::from_bytes(target), entry).is_ok()
    }

    pub fn replace_launcher(
        bin: &Path,
        name: &str,
        existing: &[u8],
        _existing_store: &Path,
        target: &[u8],
        _target_store: &Path,
        before_publish: impl FnOnce(),
    ) -> super::Swapped {
        let Ok(dir) = ardia_fs::atomic::open_dir_no_follow(bin) else {
            return super::Swapped::Failed;
        };
        crate::plugins::os_fs::pointer::replace_at(
            &dir,
            name,
            target,
            Some(existing),
            before_publish,
        )
    }

    pub fn launcher_runs(entry: &Path, _target: &[u8], _store: &Path) -> bool {
        std::fs::metadata(entry).is_ok()
    }

    pub fn same_file(entry: &Path, other: &Path) -> bool {
        match (std::fs::metadata(entry), std::fs::metadata(other)) {
            (Ok(here), Ok(there)) => here.dev() == there.dev() && here.ino() == there.ino(),
            _ => false,
        }
    }

    pub fn shadowed(dir: &Path, name: &str) -> Option<PathBuf> {
        let path = dir.join(name);
        std::fs::metadata(&path)
            .is_ok_and(|meta| meta.is_file() && meta.mode() & 0o111 != 0)
            .then_some(path)
    }

    pub fn is_ardia_launcher(path: &Path) -> bool {
        super::USES_BROWSER_LAUNCHER && super::ardia_launcher::is_ardia_launcher(path)
    }

    pub fn browser_launcher(dirs: &[PathBuf], name: &str) -> Option<PathBuf> {
        if !super::USES_BROWSER_LAUNCHER || name != "ardia" {
            return None;
        }
        dirs.iter()
            .filter_map(|dir| shadowed(dir, name))
            .find_map(|path| super::ardia_launcher::launch_script(&path))
            .or_else(|| super::ardia_launcher::installed_launcher(&std::env::current_exe().ok()?))
    }

    pub fn runnable_name(_path: &Path) -> bool {
        true
    }

    pub fn launchable_path(_relative: &str) -> bool {
        true
    }

    pub fn bin_shadow(_bin: &Path, _name: &str) -> Option<PathBuf> {
        None
    }

    pub fn without_links(_path: &Path) -> bool {
        true
    }

    pub fn executable(meta: &Metadata) -> bool {
        meta.mode() & 0o111 != 0
    }

    pub fn plain_mode(meta: &Metadata) -> bool {
        meta.mode() & 0o7022 == 0
    }

    pub fn link_count(file: &File) -> Option<u64> {
        file.metadata().ok().map(|meta| meta.nlink())
    }
}

#[cfg(windows)]
mod imp {
    use std::fs::{File, Metadata, OpenOptions};
    use std::io::{self, Read, Seek, Write};
    use std::os::windows::ffi::OsStrExt;
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
    use std::path::{Path, PathBuf};

    use windows_sys::Win32::Storage::FileSystem as fs;

    use super::super::{CURRENT, launcher_owner, resolved};
    use super::cmd;
    use crate::fs_modes::{NO_FOLLOW, OpenFlags};
    use crate::plugins::beneath::{
        ANCESTOR_CHANGES, FOLDER_CHANGES, open_for_security, others_may_change, ours,
        owned_by_us_or_the_system,
    };
    use crate::plugins::os_fs::{is_reparse, pointer};

    const RUNNABLE: [&str; 4] = ["exe", "com", "cmd", "bat"];

    pub fn system_dirs() -> Vec<PathBuf> {
        let root = std::env::var_os("SYSTEMROOT")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
        vec![
            root.join("System32"),
            root.clone(),
            root.join(r"System32\Wbem"),
            root.join(r"System32\WindowsPowerShell\v1.0"),
            root.join(r"System32\OpenSSH"),
        ]
    }

    pub fn path_bytes(path: &Path) -> Vec<u8> {
        normalized(path).into_bytes()
    }

    fn normalized(path: &Path) -> String {
        crate::plugins::os_fs::strip_verbatim_str(&path.to_string_lossy()).replace('\\', "/")
    }

    pub fn private_folder(path: &Path) -> bool {
        std::fs::symlink_metadata(path).is_ok_and(|meta| meta.is_dir() && !is_reparse(&meta))
            && open_for_security(path)
                .is_ok_and(|file| ours(&file) && !others_may_change(&file, FOLDER_CHANGES, true))
    }

    pub fn owned_folder(path: &Path) -> bool {
        std::fs::metadata(path).is_ok_and(|meta| meta.is_dir())
            && open_for_security(path).is_ok_and(|file| ours(&file))
    }

    pub fn others_can_write(path: &Path) -> bool {
        open_for_security(path).map_or(true, |file| others_may_change(&file, FOLDER_CHANGES, true))
    }

    pub fn trusted_ancestor(path: &Path) -> bool {
        std::fs::metadata(path).is_ok_and(|meta| meta.is_dir())
            && open_for_security(path).is_ok_and(|file| {
                owned_by_us_or_the_system(&file)
                    && !others_may_change(&file, ANCESTOR_CHANGES, false)
            })
    }

    pub fn launcher_file(name: &str) -> String {
        format!("{name}.cmd")
    }

    pub fn program_of(file: &str) -> Option<String> {
        file.strip_suffix(".cmd").map(str::to_owned)
    }

    struct Launcher {
        owner: String,
        rest: String,
    }

    fn parse(target: &[u8], store: &Path) -> Option<Launcher> {
        let owner = launcher_owner(target, store)?;
        let text = std::str::from_utf8(target).ok()?;
        let base = normalized(store);
        let rest = text
            .strip_prefix(base.trim_end_matches('/'))?
            .strip_prefix('/')?
            .strip_prefix(owner.as_str())?
            .strip_prefix('/')?
            .strip_prefix(CURRENT)?
            .strip_prefix('/')?
            .to_owned();
        Some(Launcher { owner, rest })
    }

    pub fn launcher_text(target: &[u8], store: &Path, bin: &Path) -> Option<String> {
        let Launcher { owner, rest } = parse(target, store)?;
        let climb = cmd::climb(&normalized(&resolved(bin)?), &normalized(&resolved(store)?))?;
        cmd::text(&owner, CURRENT, &rest, &climb)
    }

    pub fn read_launcher(entry: &Path, store: &Path) -> Option<Vec<u8>> {
        let bytes = cmd::read_bytes(
            || {
                let file = OpenOptions::new()
                    .read(true)
                    .open_flags(NO_FOLLOW)
                    .open(entry)?;
                let meta = file.metadata()?;
                if !meta.is_file() || is_reparse(&meta) {
                    return Err(io::ErrorKind::InvalidData.into());
                }
                Ok((file, meta.len()))
            },
            std::thread::sleep,
        )
        .ok()?;
        let text = std::str::from_utf8(&bytes).ok()?;
        let base = normalized(store);
        let target =
            format!("{}/{}", base.trim_end_matches('/'), cmd::marker_of(text)?).into_bytes();
        (launcher_text(&target, store, entry.parent()?)? == text).then_some(target)
    }

    pub fn write_launcher(entry: &Path, target: &[u8], store: &Path) -> bool {
        let (Some(bin), Some(name)) = (entry.parent(), entry.file_name().and_then(|s| s.to_str()))
        else {
            return false;
        };
        let Some(text) = launcher_text(target, store, bin) else {
            return false;
        };
        crate::plugins::beneath::Folder::open(bin)
            .and_then(|folder| folder.write_atomic(name, text.as_bytes(), false))
            .is_ok()
    }

    pub fn replace_launcher(
        bin: &Path,
        name: &str,
        existing: &[u8],
        existing_store: &Path,
        target: &[u8],
        target_store: &Path,
        before_publish: impl FnOnce(),
    ) -> super::Swapped {
        use super::Swapped;
        let (Ok(folder), Some(text), Some(expected)) = (
            crate::plugins::beneath::Folder::open(bin),
            launcher_text(target, target_store, bin),
            launcher_text(existing, existing_store, bin),
        ) else {
            return Swapped::Failed;
        };
        before_publish();
        match replace_checked(&folder, name, expected.as_bytes(), text.as_bytes(), || {
            Ok(())
        }) {
            Ok(true) => Swapped::Done,
            Ok(false) => Swapped::Changed,
            Err(error) if error.kind() == io::ErrorKind::NotFound => Swapped::Changed,
            Err(_) => Swapped::Failed,
        }
    }

    fn replace_checked(
        folder: &crate::plugins::beneath::Folder,
        name: &str,
        expected: &[u8],
        replacement: &[u8],
        before_commit: impl FnOnce() -> io::Result<()>,
    ) -> io::Result<bool> {
        use crate::plugins::beneath::file_identity;
        use libloading::os::windows::{LOAD_LIBRARY_SEARCH_SYSTEM32, Library};
        use std::ptr::{null, null_mut};
        use windows_sys::Win32::Foundation::{HANDLE, INVALID_HANDLE_VALUE};
        use windows_sys::Win32::Security::SECURITY_ATTRIBUTES;
        use windows_sys::core::{BOOL, GUID, PCWSTR};

        type CreateTransactionFn = unsafe extern "system" fn(
            *mut SECURITY_ATTRIBUTES,
            *mut GUID,
            u32,
            u32,
            u32,
            u32,
            PCWSTR,
        ) -> HANDLE;
        type CommitTransactionFn = unsafe extern "system" fn(HANDLE) -> BOOL;

        struct Transactions {
            _library: libloading::Library,
            create: CreateTransactionFn,
            commit: CommitTransactionFn,
        }
        static KTM: std::sync::LazyLock<io::Result<Transactions>> =
            std::sync::LazyLock::new(|| {
                let ktm: libloading::Library =
                    unsafe { Library::load_with_flags("ktmw32.dll", LOAD_LIBRARY_SEARCH_SYSTEM32) }
                        .map_err(io::Error::other)?
                        .into();
                Ok(Transactions {
                    create: *unsafe { ktm.get(b"CreateTransaction\0") }
                        .map_err(io::Error::other)?,
                    commit: *unsafe { ktm.get(b"CommitTransaction\0") }
                        .map_err(io::Error::other)?,
                    _library: ktm,
                })
            });
        let functions = KTM
            .as_ref()
            .map_err(|error| io::Error::other(error.to_string()))?;
        let create_transaction = functions.create;
        let commit_transaction = functions.commit;
        let _exclusive = cmd::LAUNCHER_IO.write();
        let pinned = folder.open_regular(name)?;
        let path = folder.path()?.join(name);
        let wide: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
        let raw = unsafe { create_transaction(null_mut(), null_mut(), 0, 0, 0, 0, null()) };
        if raw == INVALID_HANDLE_VALUE {
            return Err(io::Error::last_os_error());
        }
        let transaction = unsafe { OwnedHandle::from_raw_handle(raw) };
        let handle = unsafe {
            fs::CreateFileTransactedW(
                wide.as_ptr(),
                fs::FILE_GENERIC_READ | fs::FILE_GENERIC_WRITE,
                fs::FILE_SHARE_READ,
                null(),
                fs::OPEN_EXISTING,
                fs::FILE_FLAG_OPEN_REPARSE_POINT,
                null_mut(),
                transaction.as_raw_handle(),
                null(),
                null(),
            )
        };
        if handle == INVALID_HANDLE_VALUE {
            return Err(io::Error::last_os_error());
        }
        let mut file = unsafe { File::from_raw_handle(handle) };
        let meta = file.metadata()?;
        if !meta.is_file()
            || is_reparse(&meta)
            || link_count(&file) != Some(1)
            || file_identity(&file)? != file_identity(&pinned)?
            || meta.len() != expected.len() as u64
        {
            return Ok(false);
        }
        drop(pinned);
        let mut actual = vec![0; expected.len()];
        file.read_exact(&mut actual)?;
        if actual != expected {
            return Ok(false);
        }
        file.rewind()?;
        file.write_all(replacement)?;
        file.set_len(replacement.len() as u64)?;
        drop(file);
        before_commit()?;
        if unsafe { commit_transaction(transaction.as_raw_handle()) } == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(true)
    }

    pub fn launcher_runs(_entry: &Path, target: &[u8], store: &Path) -> bool {
        let Some(Launcher { owner, rest }) = parse(target, store) else {
            return false;
        };
        let plugin_dir = store.join(owner);
        pointer::read(&plugin_dir, CURRENT)
            .filter(|version| cmd::is_version(version))
            .is_some_and(|version| plugin_dir.join(version).join(rest).is_file())
    }

    pub fn same_file(_entry: &Path, _other: &Path) -> bool {
        false
    }

    pub fn shadowed(dir: &Path, name: &str) -> Option<PathBuf> {
        let listed = std::env::var("PATHEXT").unwrap_or_default();
        cmd::shadowing_extensions(&listed)
            .into_iter()
            .chain([".cmd".to_owned()])
            .map(|extension| dir.join(format!("{name}{extension}")))
            .find(|path| path.is_file())
    }

    pub fn is_ardia_launcher(_path: &Path) -> bool {
        false
    }

    pub fn browser_launcher(_dirs: &[PathBuf], _name: &str) -> Option<PathBuf> {
        None
    }

    pub fn without_links(path: &Path) -> bool {
        path.ancestors()
            .filter(|step| std::fs::symlink_metadata(step).is_ok())
            .all(|step| std::fs::symlink_metadata(step).is_ok_and(|meta| !is_reparse(&meta)))
    }

    pub fn bin_shadow(bin: &Path, name: &str) -> Option<PathBuf> {
        let listed = std::env::var("PATHEXT").unwrap_or_default();
        cmd::shadowing_extensions(&listed)
            .into_iter()
            .map(|extension| bin.join(format!("{name}{extension}")))
            .find(|path| std::fs::symlink_metadata(path).is_ok())
    }

    pub fn launchable_path(relative: &str) -> bool {
        cmd::launchable(relative)
    }

    pub fn runnable_name(path: &Path) -> bool {
        path.extension()
            .and_then(|extension| extension.to_str())
            .is_some_and(|extension| {
                RUNNABLE
                    .iter()
                    .any(|runnable| runnable.eq_ignore_ascii_case(extension))
            })
    }

    pub fn executable(_meta: &Metadata) -> bool {
        true
    }

    pub fn plain_mode(_meta: &Metadata) -> bool {
        true
    }

    pub fn link_count(file: &File) -> Option<u64> {
        let mut info: fs::FILE_STANDARD_INFO = unsafe { std::mem::zeroed() };
        let read = unsafe {
            fs::GetFileInformationByHandleEx(
                file.as_raw_handle(),
                fs::FileStandardInfo,
                (&raw mut info).cast(),
                std::mem::size_of::<fs::FILE_STANDARD_INFO>() as u32,
            )
        };
        (read != 0).then_some(u64::from(info.NumberOfLinks))
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use crate::plugins::beneath::Folder;

        #[test]
        fn a_verified_launcher_stays_protected_through_commit() {
            let dir = tempfile::tempdir().unwrap();
            let root = std::fs::canonicalize(dir.path()).unwrap();
            let folder = Folder::open(&root).unwrap();
            let name = "ardia.cmd";
            let entry = root.join(name);
            std::fs::write(&entry, b"previous launcher").unwrap();
            let changed = replace_checked(&folder, name, b"previous launcher", b"next", || {
                assert!(cmd::LAUNCHER_IO.is_locked_exclusive());
                assert_eq!(std::fs::read(&entry).unwrap(), b"previous launcher");
                assert!(folder.replace(name, b"another installer").is_err());
                Ok(())
            });
            assert!(changed.unwrap());
            assert_eq!(std::fs::read(&entry).unwrap(), b"next");
            assert_eq!(folder.all_names().unwrap(), [name]);
        }

        #[test]
        fn aborting_a_verified_launcher_update_leaves_the_original_bytes() {
            let dir = tempfile::tempdir().unwrap();
            let root = std::fs::canonicalize(dir.path()).unwrap();
            let folder = Folder::open(&root).unwrap();
            let entry = root.join("ardia.cmd");
            std::fs::write(&entry, b"original").unwrap();
            let result = replace_checked(
                &folder,
                "ardia.cmd",
                b"original",
                b"longer launcher",
                || Err(io::ErrorKind::Interrupted.into()),
            );
            assert_eq!(result.unwrap_err().kind(), io::ErrorKind::Interrupted);
            assert_eq!(std::fs::read(entry).unwrap(), b"original");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::cmd::{LAUNCHER_IO, read_bytes};
    use std::io::{self, Read};

    #[test]
    fn launcher_read_excludes_transactions_from_open_through_close() {
        struct Reader;

        impl Read for Reader {
            fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
                assert!(LAUNCHER_IO.try_write().is_none());
                Ok(0)
            }
        }

        impl Drop for Reader {
            fn drop(&mut self) {
                assert!(LAUNCHER_IO.try_write().is_none());
            }
        }

        let bytes = read_bytes(
            || {
                assert!(LAUNCHER_IO.try_write().is_none());
                Ok((Reader, 0))
            },
            |_| panic!(),
        )
        .unwrap();
        assert!(bytes.is_empty());
    }
}
