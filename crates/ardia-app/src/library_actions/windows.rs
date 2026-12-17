use ardia_state::downloads::FileIdentity;

pub(super) fn open_without_following(path: &str) -> Option<std::fs::File> {
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    options.open(path).ok()
}

fn open_reparse_point(path: &std::path::Path) -> Option<std::fs::File> {
    use std::os::windows::fs::OpenOptionsExt as _;
    const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
    const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
    std::fs::OpenOptions::new()
        .access_mode(0)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)
        .ok()
}

pub(super) fn identity_without_following(path: &std::path::Path) -> Option<FileIdentity> {
    if path.as_os_str().is_empty() {
        return None;
    }
    let file = open_reparse_point(path)?;
    FileIdentity::of_file(&file)
}

pub(super) fn regular_file_identity(path: &std::path::Path) -> Option<FileIdentity> {
    if path.as_os_str().is_empty() {
        return None;
    }
    let file = open_reparse_point(path)?;
    let meta = file.metadata().ok()?;
    if !meta.is_file() || meta.file_type().is_symlink() {
        return None;
    }
    FileIdentity::of_file(&file)
}

pub(crate) fn exclusive_rename_path(
    from: impl AsRef<std::path::Path>,
    to: impl AsRef<std::path::Path>,
) -> bool {
    use std::os::windows::ffi::OsStrExt;
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn MoveFileExW(existing: *const u16, new: *const u16, flags: u32) -> i32;
    }
    let encode = |path: &std::path::Path| -> Option<Vec<u16>> {
        let wide: Vec<u16> = path.as_os_str().encode_wide().collect();
        if wide.contains(&0) {
            return None;
        }
        Some(wide.into_iter().chain(std::iter::once(0)).collect())
    };
    let (Some(from), Some(to)) = (encode(from.as_ref()), encode(to.as_ref())) else {
        return false;
    };
    unsafe { MoveFileExW(from.as_ptr(), to.as_ptr(), 0) != 0 }
}
