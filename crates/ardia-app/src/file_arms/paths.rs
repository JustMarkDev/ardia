pub const MAX_PATH_BYTES: usize = 1024;
pub const MAX_NAME_BYTES: usize = 255;

pub fn path_problem(value: &str) -> Option<String> {
    if value.is_empty() {
        return Some("a path is a non-empty string".into());
    }
    if !value.starts_with('/') {
        return Some(format!("{} isn't an absolute path", clipped(value, 80)));
    }
    if value.contains(['\0', '\r', '\n']) {
        return Some("a path can't hold a NUL or a line break".into());
    }
    if value.len() > MAX_PATH_BYTES {
        return Some(format!("a path is at most {MAX_PATH_BYTES} bytes"));
    }
    if value.split('/').any(|part| part == "." || part == "..") {
        return Some("a path can't step through . or ..".into());
    }
    None
}

pub fn clipped(text: &str, units: usize) -> String {
    String::from_utf16_lossy(&text.encode_utf16().take(units).collect::<Vec<u16>>())
}

fn is_newline(c: char) -> bool {
    matches!(
        c,
        '\u{000A}' | '\u{000B}' | '\u{000C}' | '\u{000D}' | '\u{0085}' | '\u{2028}' | '\u{2029}'
    )
}

pub fn well_formed(value: &str) -> Result<String, &'static str> {
    if value.is_empty() {
        return Err("notAbsolute");
    }
    if value.contains('\0') || value.chars().any(is_newline) {
        return Err("badCharacters");
    }
    if !value.starts_with('/') {
        return Err("notAbsolute");
    }
    if value.len() > MAX_PATH_BYTES {
        return Err("tooLong");
    }
    if value.split('/').any(|part| part == "." || part == "..") {
        return Err("traversal");
    }
    let mut path = value;
    while path.len() > 1 && path.ends_with('/') {
        path = &path[..path.len() - 1];
    }
    Ok(path.to_owned())
}

pub fn parent_of(path: &str) -> String {
    match path.rfind('/') {
        Some(0) | None => "/".into(),
        Some(at) => path[..at].to_owned(),
    }
}

pub fn last_of(path: &str) -> String {
    path.rsplit('/').next().unwrap_or_default().to_owned()
}

pub fn join(folder: &str, name: &str) -> String {
    if folder.ends_with('/') {
        format!("{folder}{name}")
    } else {
        format!("{folder}/{name}")
    }
}

pub fn fit_bytes(text: &str, max: usize) -> String {
    if text.len() <= max {
        return text.to_owned();
    }
    let mut end = max;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    text[..end].to_owned()
}

pub fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= MAX_NAME_BYTES
        && name != "."
        && name != ".."
        && !name.contains('/')
        && !name.contains('\0')
}

pub fn safe_name(name: &str) -> String {
    let replaced: String = name
        .replace(['/', ':'], "_")
        .replace('\0', "")
        .chars()
        .map(|c| if is_newline(c) { ' ' } else { c })
        .collect();
    let trimmed = replaced
        .trim_matches(|c: char| c == ' ' || c == '\t' || (c.is_whitespace() && !is_newline(c)));
    let base = trimmed.trim_start_matches('.');
    let base = if base.is_empty() { "download" } else { base };
    fit_bytes(base, MAX_NAME_BYTES)
}

fn split_extension(name: &str) -> (&str, &str) {
    match name.rfind('.') {
        Some(at) if at > 0 && at + 1 < name.len() => (&name[..at], &name[at + 1..]),
        _ => (name, ""),
    }
}

pub fn numbered(name: &str, n: u32) -> String {
    let (stem, ext) = split_extension(name);
    let mut tail = if ext.is_empty() {
        format!(" ({n})")
    } else {
        format!(" ({n}).{ext}")
    };
    if tail.len() >= MAX_NAME_BYTES {
        tail = format!(" ({n})");
    }
    let stem = if stem.len() + tail.len() > MAX_NAME_BYTES {
        fit_bytes(stem, MAX_NAME_BYTES - tail.len())
    } else {
        stem.to_owned()
    };
    format!("{stem}{tail}")
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Placed {
    pub ok: bool,
    pub path: String,
    pub bytes: u64,
    pub reason: Option<String>,
    pub recovery_path: Option<String>,
    pub source_left: bool,
}

impl Placed {
    fn failure(reason: &str) -> Self {
        Self {
            reason: Some(reason.into()),
            ..Self::default()
        }
    }
}

#[cfg(unix)]
mod unix {
    use std::ffi::CString;
    use std::os::fd::AsRawFd;
    use std::path::Path;

    use ardia_fs::atomic::{self, CopyMode};

    use super::{
        MAX_NAME_BYTES, Placed, fit_bytes, join, last_of, numbered, parent_of, safe_name,
        split_extension, valid_name, well_formed,
    };

    const LONGEST_PATH_BYTES: usize = libc::PATH_MAX as usize - 1;
    const SHORTEST_STAGED_NAME: usize = 16;

    impl Placed {
        fn recovering(reason: &str, recovery: String) -> Self {
            Self {
                reason: Some(reason.into()),
                recovery_path: Some(recovery),
                ..Self::default()
            }
        }

        fn landed(target: &str, bytes: u64) -> Self {
            Self {
                ok: true,
                path: target.to_owned(),
                bytes,
                ..Self::default()
            }
        }
    }

    fn c_path(path: &str) -> Option<CString> {
        CString::new(path).ok()
    }

    fn errno() -> i32 {
        std::io::Error::last_os_error().raw_os_error().unwrap_or(0)
    }

    fn lstat(path: &str) -> Result<libc::stat, i32> {
        let c = c_path(path).ok_or(libc::EINVAL)?;
        let mut info: libc::stat = unsafe { std::mem::zeroed() };
        if unsafe { libc::lstat(c.as_ptr(), &mut info) } == 0 {
            Ok(info)
        } else {
            Err(errno())
        }
    }

    fn stat(path: &str) -> Result<libc::stat, i32> {
        let c = c_path(path).ok_or(libc::EINVAL)?;
        let mut info: libc::stat = unsafe { std::mem::zeroed() };
        if unsafe { libc::stat(c.as_ptr(), &mut info) } == 0 {
            Ok(info)
        } else {
            Err(errno())
        }
    }

    fn accessible(path: &str, mode: libc::c_int) -> bool {
        c_path(path).is_some_and(|c| unsafe { libc::access(c.as_ptr(), mode) } == 0)
    }

    pub fn resolved(path: &str) -> Option<String> {
        let c = c_path(path)?;
        let mut buffer = vec![0 as libc::c_char; libc::PATH_MAX as usize + 1];
        let made = unsafe { libc::realpath(c.as_ptr(), buffer.as_mut_ptr()) };
        if made.is_null() {
            return None;
        }
        let text = unsafe { std::ffi::CStr::from_ptr(buffer.as_ptr()) };
        Some(text.to_string_lossy().into_owned())
    }

    pub(super) fn missing(path: &str) -> bool {
        matches!(lstat(path), Err(e) if e == libc::ENOENT)
    }

    pub fn chosen_path(value: &str) -> Result<String, &'static str> {
        let path = well_formed(value)?;
        if lstat(&path).is_ok_and(|leaf| atomic::is_symlink(&leaf)) {
            return Err("symlink");
        }
        let Some(folder) = resolved(&parent_of(&path)) else {
            let e = errno();
            return Err(if e == libc::ENOENT || e == libc::ENOTDIR {
                "missing"
            } else {
                "unreadable"
            });
        };
        let canonical = join(&folder, &last_of(&path));
        let info = match lstat(&canonical) {
            Ok(info) => info,
            Err(e) => {
                return Err(if e == libc::ENOENT || e == libc::ENOTDIR {
                    "missing"
                } else {
                    "unreadable"
                });
            }
        };
        if atomic::is_symlink(&info) {
            return Err("symlink");
        }
        if atomic::is_dir(&info) {
            return Err("folderUpload");
        }
        if !atomic::is_regular(&info) {
            return Err("notAFile");
        }
        if !accessible(&canonical, libc::R_OK) {
            return Err("unreadable");
        }
        Ok(canonical)
    }

    pub fn download_target(value: &str) -> Result<(String, bool), &'static str> {
        let path = well_formed(value)?;
        let name = last_of(&path);
        if !valid_name(&name) {
            return Err("badName");
        }
        match lstat(&path) {
            Ok(info) => {
                if atomic::is_symlink(&info) {
                    return Err("symlink");
                }
                if !atomic::is_dir(&info) {
                    return Err("exists");
                }
                let Some(canonical) =
                    resolved(&path).filter(|c| accessible(c, libc::W_OK | libc::X_OK))
                else {
                    return Err("folderNotWritable");
                };
                return Ok((canonical, true));
            }
            Err(e) if e != libc::ENOENT => {
                return Err(if e == libc::ENOTDIR {
                    "notAFolder"
                } else {
                    "unreadable"
                });
            }
            Err(_) => {}
        }
        let Some(parent) = resolved(&parent_of(&path)) else {
            return Err("folderMissing");
        };
        if !stat(&parent).is_ok_and(|info| atomic::is_dir(&info)) {
            return Err("notAFolder");
        }
        if !accessible(&parent, libc::W_OK | libc::X_OK) {
            return Err("folderNotWritable");
        }
        let target = join(&parent, &name);
        if !missing(&target) {
            return Err("exists");
        }
        Ok((target, false))
    }

    pub fn free_path_in(folder: &str, name: &str) -> Result<String, &'static str> {
        let safe = safe_name(name);
        let mut candidate = join(folder, &safe);
        let mut n = 1;
        while n < 100 && !missing(&candidate) {
            candidate = join(folder, &numbered(&safe, n));
            n += 1;
        }
        if missing(&candidate) {
            Ok(candidate)
        } else {
            Err("noFreeName")
        }
    }

    fn still_free(target: &str) -> Result<(), &'static str> {
        let parent = parent_of(target);
        if resolved(&parent).as_deref() != Some(parent.as_str()) {
            return Err("folderChanged");
        }
        if !missing(target) {
            return Err("exists");
        }
        Ok(())
    }

    pub fn make_dir(path: &str, mode: libc::mode_t) -> Result<(), i32> {
        let c = c_path(path).ok_or(libc::EINVAL)?;
        if unsafe { libc::mkdir(c.as_ptr(), mode) } == 0 {
            Ok(())
        } else {
            Err(errno())
        }
    }

    pub fn remove_empty_dir(path: &str) {
        if let Some(c) = c_path(path) {
            unsafe { libc::rmdir(c.as_ptr()) };
        }
    }

    pub fn private_folder(folder: &str) -> bool {
        let _ = std::fs::create_dir_all(parent_of(folder));
        if let Err(e) = make_dir(folder, 0o700)
            && e != libc::EEXIST
        {
            return false;
        }
        let Ok(info) = lstat(folder) else {
            return false;
        };
        if !atomic::is_dir(&info) || info.st_uid != unsafe { libc::geteuid() } {
            return false;
        }
        if info.st_mode & 0o077 != 0 {
            let Some(c) = c_path(folder) else {
                return false;
            };
            if unsafe { libc::chmod(c.as_ptr(), 0o700) } != 0 {
                return false;
            }
        }
        true
    }

    pub fn stage_upload(canonical: &str, dir: &str) -> Result<String, &'static str> {
        if let Err(e) = make_dir(dir, 0o700)
            && e != libc::EEXIST
        {
            return Err("stagingFailed");
        }
        let folder = atomic::open_dir_no_follow(dir).map_err(|_| "stagingFailed")?;
        let folder_info = atomic::fstat(&folder).map_err(|_| "stagingFailed")?;
        if folder_info.st_uid != unsafe { libc::geteuid() } || folder_info.st_mode & 0o077 != 0 {
            return Err("stagingFailed");
        }
        let from = match atomic::open_path(
            canonical,
            libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_NONBLOCK,
        ) {
            Ok(fd) => fd,
            Err(err) => {
                return Err(if err.raw_os_error() == Some(libc::ELOOP) {
                    "symlink"
                } else {
                    "unreadable"
                });
            }
        };
        let info = atomic::fstat(&from).map_err(|_| "unreadable")?;
        if !atomic::is_regular(&info) {
            return Err("notAFile");
        }
        let name = last_of(canonical);
        if !valid_name(&name) {
            return Err("badName");
        }
        if atomic::clone_or_copy_at(&from, &folder, &name).is_err() {
            return Err("stagingFailed");
        }
        Ok(join(dir, &name))
    }

    fn fit_name(name: &str, budget: usize) -> String {
        if name.len() <= budget {
            return name.to_owned();
        }
        let (stem, ext) = split_extension(name);
        if !ext.is_empty() && !stem.is_empty() && ext.len() + 2 <= budget {
            return format!("{}.{ext}", fit_bytes(stem, budget - ext.len() - 1));
        }
        fit_bytes(name, budget)
    }

    fn make_temporary_folder(pattern: &str) -> Option<String> {
        let mut buffer = CString::new(pattern).ok()?.into_bytes_with_nul();
        let made = unsafe { libc::mkdtemp(buffer.as_mut_ptr().cast()) };
        if made.is_null() {
            return None;
        }
        buffer.pop();
        String::from_utf8(buffer).ok()
    }

    pub fn plan_staging(
        folder: &str,
        tag: &str,
        name: &str,
        fallback_root: Option<&str>,
    ) -> Result<(String, String), &'static str> {
        let mut patterns = vec![
            join(folder, &format!(".ardia-arm-{tag}-XXXXXX")),
            join(folder, ".ardia-XXXXXX"),
        ];
        if let Some(root) = fallback_root.filter(|r| !r.is_empty()) {
            patterns.push(join(root, &format!("{tag}-XXXXXX")));
        }
        let safe = safe_name(name);
        let mut chosen = None;
        'passes: for pass in 0..2 {
            for pattern in &patterns {
                let used = pattern.len() + 1;
                if used >= LONGEST_PATH_BYTES {
                    continue;
                }
                let budget = (LONGEST_PATH_BYTES - used).min(MAX_NAME_BYTES);
                let fits = if pass == 0 {
                    budget >= safe.len()
                } else {
                    budget >= SHORTEST_STAGED_NAME
                };
                if fits {
                    chosen = Some((pattern.clone(), fit_name(&safe, budget)));
                    break 'passes;
                }
            }
        }
        let (pattern, fitted) = chosen.ok_or("tooLong")?;
        let made = make_temporary_folder(&pattern).ok_or("folderNotWritable")?;
        Ok((made, fitted))
    }

    fn random_suffix() -> String {
        let (a, b) = (crate::posix::random_u32(), crate::posix::random_u32());
        format!("{a:08x}{b:08x}")
    }

    fn remove_if_same(
        path: &str,
        device: libc::dev_t,
        inode: libc::ino_t,
    ) -> (bool, Option<String>) {
        let removing = join(
            &parent_of(path),
            &format!(".ardia-removing-{}", random_suffix()),
        );
        if atomic::rename_excl_raw(libc::AT_FDCWD, path, libc::AT_FDCWD, &removing).is_err() {
            return (false, None);
        }
        if let Ok(taken) = lstat(&removing)
            && taken.st_dev == device
            && taken.st_ino == inode
            && std::fs::remove_file(&removing).is_ok()
        {
            return (true, None);
        }
        if atomic::rename_excl_raw(libc::AT_FDCWD, &removing, libc::AT_FDCWD, path).is_err() {
            return (false, Some(removing));
        }
        (false, None)
    }

    pub fn place_file(source: &str, target: &str) -> Placed {
        if let Err(reason) = well_formed(source).and_then(|_| well_formed(target)) {
            return Placed::failure(reason);
        }
        let from =
            match atomic::open_path(source, libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_NONBLOCK) {
                Ok(fd) => fd,
                Err(err) => {
                    return Placed::failure(if err.raw_os_error() == Some(libc::ELOOP) {
                        "symlink"
                    } else {
                        "sourceMissing"
                    });
                }
            };
        let Ok(info) = atomic::fstat(&from) else {
            return Placed::failure("sourceMissing");
        };
        if !atomic::is_regular(&info) {
            return Placed::failure("notAFile");
        }
        let bytes = info.st_size.max(0) as u64;
        if source == target {
            return Placed::landed(target, bytes);
        }
        let parent = parent_of(target);
        let name = last_of(target);
        if !valid_name(&name) {
            return Placed::failure("badName");
        }
        if let Err(reason) = still_free(target) {
            return Placed::failure(reason);
        }
        let Ok(dir) = atomic::open_dir_no_follow(&parent) else {
            return Placed::failure("folderChanged");
        };
        if atomic::directory_path(&dir).as_deref() != Some(Path::new(&parent)) {
            return Placed::failure("folderChanged");
        }
        let temporary = format!(".ardia-placing-{}", random_suffix());
        let d = dir.as_raw_fd();
        match atomic::rename_excl_raw(libc::AT_FDCWD, source, d, &temporary) {
            Ok(()) => {
                let same = atomic::fstat_at(&dir, &temporary)
                    .is_ok_and(|moved| moved.st_dev == info.st_dev && moved.st_ino == info.st_ino);
                if !same {
                    if atomic::rename_excl_raw(d, &temporary, libc::AT_FDCWD, source).is_err() {
                        return Placed::recovering("sourceChanged", join(&parent, &temporary));
                    }
                    return Placed::failure("sourceChanged");
                }
                match atomic::rename_excl_at(&dir, &temporary, &dir, &name) {
                    Ok(()) => Placed::landed(target, bytes),
                    Err(failed) => {
                        let reason = if failed.raw_os_error() == Some(libc::EEXIST) {
                            "exists"
                        } else {
                            "moveFailed"
                        };
                        if atomic::rename_excl_raw(d, &temporary, libc::AT_FDCWD, source).is_err() {
                            return Placed::recovering(reason, join(&parent, &temporary));
                        }
                        Placed::failure(reason)
                    }
                }
            }
            Err(e) if e.raw_os_error() != Some(libc::EXDEV) => Placed::failure("moveFailed"),
            Err(_) => {
                if atomic::copy_file_at(&from, &dir, &temporary, CopyMode::PreserveMetadata)
                    .is_err()
                {
                    return Placed::failure("moveFailed");
                }
                if let Err(failed) = atomic::rename_excl_at(&dir, &temporary, &dir, &name) {
                    let _ = atomic::unlink_at(&dir, &temporary);
                    return Placed::failure(if failed.raw_os_error() == Some(libc::EEXIST) {
                        "exists"
                    } else {
                        "moveFailed"
                    });
                }
                let (removed, retained) = remove_if_same(source, info.st_dev, info.st_ino);
                let mut placed = Placed::landed(target, bytes);
                if !removed {
                    placed.source_left = true;
                    placed.recovery_path = retained;
                }
                placed
            }
        }
    }
}

#[cfg(unix)]
pub use unix::{
    chosen_path, download_target, free_path_in, make_dir, place_file, plan_staging, private_folder,
    remove_empty_dir, resolved, stage_upload,
};

#[cfg(not(unix))]
mod unsupported {
    use super::Placed;

    const REASON: &str = "unsupported";

    pub fn resolved(path: &str) -> Option<String> {
        let _ = path;
        None
    }

    pub fn chosen_path(value: &str) -> Result<String, &'static str> {
        let _ = value;
        Err(REASON)
    }

    pub fn download_target(value: &str) -> Result<(String, bool), &'static str> {
        let _ = value;
        Err(REASON)
    }

    pub fn free_path_in(folder: &str, name: &str) -> Result<String, &'static str> {
        let _ = (folder, name);
        Err(REASON)
    }

    pub fn make_dir(path: &str, mode: u32) -> Result<(), i32> {
        let _ = (path, mode);
        Err(libc::ENOSYS)
    }

    pub fn remove_empty_dir(path: &str) {
        let _ = std::fs::remove_dir(path);
    }

    pub fn private_folder(folder: &str) -> bool {
        let _ = folder;
        false
    }

    pub fn stage_upload(canonical: &str, dir: &str) -> Result<String, &'static str> {
        let _ = (canonical, dir);
        Err(REASON)
    }

    pub fn plan_staging(
        folder: &str,
        tag: &str,
        name: &str,
        fallback_root: Option<&str>,
    ) -> Result<(String, String), &'static str> {
        let _ = (folder, tag, name, fallback_root);
        Err(REASON)
    }

    pub fn place_file(source: &str, target: &str) -> Placed {
        let _ = (source, target);
        Placed::failure(REASON)
    }
}

#[cfg(not(unix))]
pub use unsupported::*;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn path_problems_read_like_the_old_app() {
        assert_eq!(
            path_problem("relative.txt").as_deref(),
            Some("relative.txt isn't an absolute path")
        );
        assert_eq!(
            path_problem("/a/../b").as_deref(),
            Some("a path can't step through . or ..")
        );
        assert_eq!(
            path_problem("/a\nb").as_deref(),
            Some("a path can't hold a NUL or a line break")
        );
        assert_eq!(
            path_problem(&format!("/{}", "x".repeat(1100))).as_deref(),
            Some("a path is at most 1024 bytes")
        );
        assert_eq!(
            path_problem(""),
            Some("a path is a non-empty string".into())
        );
        assert_eq!(path_problem("/Users/me/file.txt"), None);
        assert_eq!(
            path_problem(&"y".repeat(200)),
            Some(format!("{} isn't an absolute path", "y".repeat(80)))
        );
    }

    #[test]
    fn safe_names_drop_separators_leading_dots_and_line_breaks() {
        assert_eq!(safe_name("../a/b:c"), "_a_b_c");
        assert_eq!(safe_name("  .hidden\nname "), "hidden name");
        assert_eq!(safe_name(""), "download");
        assert_eq!(numbered("a.tar", 2), "a (2).tar");
        assert_eq!(numbered("noext", 1), "noext (1)");
        assert!(safe_name(&"é".repeat(300)).len() <= MAX_NAME_BYTES);
    }

    #[cfg(unix)]
    mod unix_tests {
        use super::super::unix::missing;
        use super::*;

        fn text(path: &std::path::Path) -> String {
            path.to_string_lossy().into_owned()
        }

        #[test]
        fn a_chosen_upload_is_a_real_readable_regular_file() {
            let dir = tempfile::tempdir().expect("dir");
            let root = resolved(&text(dir.path())).expect("root");
            let file = join(&root, "report.pdf");
            std::fs::write(&file, "pdf").expect("write");
            assert_eq!(chosen_path(&file), Ok(file.clone()));
            assert_eq!(chosen_path(&root), Err("folderUpload"));
            assert_eq!(chosen_path(&join(&root, "gone.txt")), Err("missing"));
            let link = join(&root, "link.pdf");
            std::os::unix::fs::symlink(&file, &link).expect("link");
            assert_eq!(chosen_path(&link), Err("symlink"));
            assert_eq!(chosen_path("relative"), Err("notAbsolute"));
            assert_eq!(chosen_path("/a/./b"), Err("traversal"));
        }

        #[test]
        fn a_download_target_is_a_new_file_in_a_real_folder_or_a_folder() {
            let dir = tempfile::tempdir().expect("dir");
            let root = resolved(&text(dir.path())).expect("root");
            assert_eq!(download_target(&root), Ok((root.clone(), true)));
            let fresh = join(&root, "invoice.zip");
            assert_eq!(download_target(&fresh), Ok((fresh.clone(), false)));
            std::fs::write(&fresh, "x").expect("write");
            assert_eq!(download_target(&fresh), Err("exists"));
            assert_eq!(
                download_target(&join(&root, "nope/inner.zip")),
                Err("folderMissing")
            );
            assert_eq!(
                download_target(&join(&fresh, "inner.zip")),
                Err("notAFolder")
            );
        }

        #[test]
        fn staging_copies_uploads_and_placing_moves_downloads_without_replacing() {
            let dir = tempfile::tempdir().expect("dir");
            let root = resolved(&text(dir.path())).expect("root");
            let source = join(&root, "a.txt");
            std::fs::write(&source, "hello").expect("write");
            assert!(private_folder(&join(&root, "stage")));
            let copy = stage_upload(&source, &join(&root, "stage/0")).expect("staged");
            assert_eq!(std::fs::read_to_string(&copy).expect("copy"), "hello");
            let target = join(&root, "b.txt");
            let placed = place_file(&source, &target);
            assert!(placed.ok, "{placed:?}");
            assert_eq!(placed.bytes, 5);
            assert!(missing(&source));
            std::fs::write(&source, "again").expect("write");
            let refused = place_file(&source, &target);
            assert_eq!(refused.reason.as_deref(), Some("exists"));
            assert_eq!(
                free_path_in(&root, "b.txt").expect("free"),
                join(&root, "b (1).txt")
            );
            let (staging, name) = plan_staging(&root, "f-1", "x/y.zip", None).expect("plan");
            assert!(staging.starts_with(&join(&root, ".ardia-arm-f-1-")));
            assert_eq!(name, "x_y.zip");
        }
    }
}
