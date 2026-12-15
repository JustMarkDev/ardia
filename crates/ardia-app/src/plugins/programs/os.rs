pub use imp::*;

#[cfg(unix)]
mod ardia_launcher;
#[cfg(all(target_os = "linux", test))]
pub use ardia_launcher::fixtures as launcher_fixtures;

#[cfg(any(windows, test))]
pub mod cmd {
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
        cfg!(target_os = "linux") && super::ardia_launcher::is_ardia_launcher(path)
    }

    pub fn browser_launcher(dirs: &[PathBuf], name: &str) -> Option<PathBuf> {
        if !cfg!(target_os = "linux") || name != "ardia" {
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
    use std::io::{Read, Write};
    use std::os::windows::io::AsRawHandle;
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

    const LAUNCHER_LIMIT: u64 = 8192;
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
        let file = OpenOptions::new()
            .read(true)
            .open_flags(NO_FOLLOW)
            .open(entry)
            .ok()?;
        if !file.metadata().ok()?.is_file() {
            return None;
        }
        let mut text = String::new();
        file.take(LAUNCHER_LIMIT).read_to_string(&mut text).ok()?;
        let base = normalized(store);
        let target =
            format!("{}/{}", base.trim_end_matches('/'), cmd::marker_of(&text)?).into_bytes();
        (launcher_text(&target, store, entry.parent()?)? == text).then_some(target)
    }

    pub fn write_launcher(entry: &Path, target: &[u8], store: &Path) -> bool {
        let Some(text) = entry
            .parent()
            .and_then(|bin| launcher_text(target, store, bin))
        else {
            return false;
        };
        let Ok(mut file) = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open_flags(NO_FOLLOW)
            .open(entry)
        else {
            return false;
        };
        if file
            .write_all(text.as_bytes())
            .and_then(|()| file.sync_all())
            .is_err()
        {
            drop(file);
            let _ = std::fs::remove_file(entry);
            return false;
        }
        true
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
}
