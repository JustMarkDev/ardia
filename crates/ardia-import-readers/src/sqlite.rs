use std::ffi::{CStr, CString, c_char, c_int, c_void};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

#[repr(C)]
struct RawDb {
    _private: [u8; 0],
}

#[repr(C)]
struct RawStmt {
    _private: [u8; 0],
}

const SQLITE_OK: c_int = 0;
const SQLITE_INTERRUPT: c_int = 9;
const SQLITE_ROW: c_int = 100;
const SQLITE_DONE: c_int = 101;
const SQLITE_OPEN_READONLY: c_int = 0x0000_0001;
const SQLITE_OPEN_URI: c_int = 0x0000_0040;
const SQLITE_NULL: c_int = 5;
const SQLITE_OPEN_READWRITE: c_int = 0x0000_0002;
const SQLITE_DESERIALIZE_FREEONCLOSE: u32 = 1;
const SQLITE_DESERIALIZE_READONLY: u32 = 4;
const SQLITE_SERIALIZE_NOCOPY: u32 = 1;

unsafe extern "C" {
    fn sqlite3_open_v2(
        filename: *const c_char,
        db: *mut *mut RawDb,
        flags: c_int,
        vfs: *const c_char,
    ) -> c_int;
    fn sqlite3_close(db: *mut RawDb) -> c_int;
    fn sqlite3_prepare_v2(
        db: *mut RawDb,
        sql: *const c_char,
        bytes: c_int,
        stmt: *mut *mut RawStmt,
        tail: *mut *const c_char,
    ) -> c_int;
    fn sqlite3_step(stmt: *mut RawStmt) -> c_int;
    fn sqlite3_finalize(stmt: *mut RawStmt) -> c_int;
    fn sqlite3_column_count(stmt: *mut RawStmt) -> c_int;
    fn sqlite3_column_name(stmt: *mut RawStmt, index: c_int) -> *const c_char;
    fn sqlite3_column_type(stmt: *mut RawStmt, index: c_int) -> c_int;
    fn sqlite3_column_int64(stmt: *mut RawStmt, index: c_int) -> i64;
    fn sqlite3_column_text(stmt: *mut RawStmt, index: c_int) -> *const u8;
    fn sqlite3_column_blob(stmt: *mut RawStmt, index: c_int) -> *const c_void;
    fn sqlite3_column_bytes(stmt: *mut RawStmt, index: c_int) -> c_int;
    fn sqlite3_busy_timeout(db: *mut RawDb, ms: c_int) -> c_int;
    fn sqlite3_progress_handler(
        db: *mut RawDb,
        ops: c_int,
        handler: Option<unsafe extern "C" fn(*mut c_void) -> c_int>,
        arg: *mut c_void,
    );
    fn sqlite3_errmsg(db: *mut RawDb) -> *const c_char;
    fn sqlite3_malloc64(bytes: u64) -> *mut c_void;
    fn sqlite3_free(pointer: *mut c_void);
    fn sqlite3_deserialize(
        db: *mut RawDb,
        schema: *const c_char,
        data: *mut u8,
        size: i64,
        capacity: i64,
        flags: u32,
    ) -> c_int;
    fn sqlite3_serialize(
        db: *mut RawDb,
        schema: *const c_char,
        size: *mut i64,
        flags: u32,
    ) -> *mut u8;
    fn sqlite3_exec(
        db: *mut RawDb,
        sql: *const c_char,
        callback: *const c_void,
        argument: *mut c_void,
        error: *mut *mut c_char,
    ) -> c_int;
}

#[cfg(test)]
pub(crate) fn write_database(path: &Path, sql: &str) {
    write_database_then(path, sql, || {});
}

#[cfg(test)]
pub(crate) fn write_database_then(path: &Path, sql: &str, while_open: impl FnOnce()) {
    const SQLITE_OPEN_CREATE: c_int = 0x0000_0004;
    let name = CString::new(path.to_string_lossy().as_bytes()).unwrap();
    let statements = CString::new(sql).unwrap();
    let mut db = std::ptr::null_mut();
    let opened = unsafe {
        sqlite3_open_v2(
            name.as_ptr(),
            &mut db,
            SQLITE_OPEN_READWRITE | SQLITE_OPEN_CREATE,
            std::ptr::null(),
        )
    };
    assert_eq!(opened, SQLITE_OK, "the test database opens");
    let ran = unsafe {
        sqlite3_exec(
            db,
            statements.as_ptr(),
            std::ptr::null(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        )
    };
    if ran == SQLITE_OK {
        while_open();
    }
    unsafe { sqlite3_close(db) };
    assert_eq!(ran, SQLITE_OK, "the test database's statements run");
}

pub struct Snapshot {
    db: *mut RawDb,
    dir: Option<PathBuf>,
}

pub struct Row<'a> {
    stmt: *mut RawStmt,
    names: &'a [String],
}

impl Row<'_> {
    fn index(&self, name: &str) -> Option<c_int> {
        self.names
            .iter()
            .position(|n| n == name)
            .map(|i| i as c_int)
    }

    fn present(&self, name: &str) -> Option<c_int> {
        let index = self.index(name)?;
        (unsafe { sqlite3_column_type(self.stmt, index) } != SQLITE_NULL).then_some(index)
    }

    pub fn int(&self, name: &str) -> Option<i64> {
        let index = self.present(name)?;
        Some(unsafe { sqlite3_column_int64(self.stmt, index) })
    }

    pub fn text(&self, name: &str) -> Option<String> {
        let bytes = self.blob(name)?;
        Some(String::from_utf8_lossy(&bytes).into_owned())
    }

    pub fn byte_len(&self, name: &str) -> Option<usize> {
        let index = self.present(name)?;
        let length = unsafe { sqlite3_column_bytes(self.stmt, index) };
        Some(length.max(0) as usize)
    }

    pub fn blob(&self, name: &str) -> Option<Vec<u8>> {
        let index = self.present(name)?;
        unsafe {
            let ty = sqlite3_column_type(self.stmt, index);
            let pointer = if ty == 3 {
                sqlite3_column_text(self.stmt, index).cast::<c_void>()
            } else {
                sqlite3_column_blob(self.stmt, index)
            };
            let length = sqlite3_column_bytes(self.stmt, index);
            if pointer.is_null() || length <= 0 {
                return Some(Vec::new());
            }
            Some(std::slice::from_raw_parts(pointer.cast::<u8>(), length as usize).to_vec())
        }
    }
}

pub const DATABASE_BYTES: u64 = 2 * 1024 * 1024 * 1024;
const COPY_CHUNK_BYTES: usize = 64 * 1024;
const PROGRESS_STEP_OPS: c_int = 1_000;

#[cfg(test)]
type ProgressHook = Box<dyn FnMut(&AtomicBool)>;

#[cfg(test)]
thread_local! {
    static PROGRESS_HOOK: std::cell::RefCell<Option<ProgressHook>> = const {
        std::cell::RefCell::new(None)
    };
}

#[cfg(feature = "test-hooks")]
thread_local! {
    static STAGING_ROOT: std::cell::RefCell<Option<PathBuf>> = const {
        std::cell::RefCell::new(None)
    };
}

#[cfg(feature = "test-hooks")]
pub fn with_staging_root<R>(root: &Path, run: impl FnOnce() -> R) -> R {
    struct Reset(Option<PathBuf>);
    impl Drop for Reset {
        fn drop(&mut self) {
            STAGING_ROOT.with(|slot| *slot.borrow_mut() = self.0.take());
        }
    }
    let previous = STAGING_ROOT.with(|slot| slot.borrow_mut().replace(root.to_path_buf()));
    let _reset = Reset(previous);
    run()
}

#[cfg(test)]
pub(crate) fn with_progress_hook<R>(
    hook: impl FnMut(&AtomicBool) + 'static,
    run: impl FnOnce() -> R,
) -> R {
    struct Reset(Option<ProgressHook>);
    impl Drop for Reset {
        fn drop(&mut self) {
            PROGRESS_HOOK.with(|slot| *slot.borrow_mut() = self.0.take());
        }
    }
    let previous = PROGRESS_HOOK.with(|slot| slot.borrow_mut().replace(Box::new(hook)));
    let _reset = Reset(previous);
    run()
}

unsafe extern "C" fn cancel_progress(arg: *mut c_void) -> c_int {
    let cancel = unsafe { &*(arg.cast::<AtomicBool>()) };
    #[cfg(test)]
    PROGRESS_HOOK.with(|slot| {
        if let Some(hook) = slot.borrow_mut().as_mut() {
            hook(cancel);
        }
    });
    c_int::from(cancel.load(Ordering::Acquire))
}

fn bounded_copy_chunks(
    source: &Path,
    to: &Path,
    limit: u64,
    cancel: Option<&AtomicBool>,
    mut on_chunk: impl FnMut(usize),
) -> std::io::Result<()> {
    use std::io::{Read, Write};
    if cancel.is_some_and(|c| c.load(Ordering::Acquire)) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::Interrupted,
            "cancelled",
        ));
    }
    let (mut file, meta) = super::open_regular(source)?;
    let too_large = || std::io::Error::new(std::io::ErrorKind::InvalidData, "too large");
    if meta.len() > limit {
        return Err(too_large());
    }
    let mut out = private_file(to)?;
    let mut buf = vec![0u8; COPY_CHUNK_BYTES];
    let mut copied = 0u64;
    loop {
        if cancel.is_some_and(|c| c.load(Ordering::Acquire)) {
            return Err(std::io::Error::new(
                std::io::ErrorKind::Interrupted,
                "cancelled",
            ));
        }
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        copied = copied.saturating_add(n as u64);
        if copied > limit {
            return Err(too_large());
        }
        out.write_all(&buf[..n])?;
        on_chunk(n);
    }
    Ok(())
}

fn private_file(path: &Path) -> std::io::Result<std::fs::File> {
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600).custom_flags(libc::O_NOFOLLOW);
    }
    options.open(path)
}

#[cfg(not(windows))]
fn private_dir(path: &Path) -> std::io::Result<()> {
    let mut builder = std::fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.create(path)
}

pub const OWNER_ONLY_SDDL: &str = "D:P(A;OICI;FA;;;OW)";

#[cfg(windows)]
fn private_dir(path: &Path) -> std::io::Result<()> {
    use std::os::windows::ffi::OsStrExt;

    use windows_sys::Win32::Foundation::{HLOCAL, LocalFree};
    use windows_sys::Win32::Security::Authorization::{
        ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
    };
    use windows_sys::Win32::Security::{PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES};
    use windows_sys::Win32::Storage::FileSystem::CreateDirectoryW;

    let sddl: Vec<u16> = OWNER_ONLY_SDDL
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let mut descriptor: PSECURITY_DESCRIPTOR = std::ptr::null_mut();
    let converted = unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            sddl.as_ptr(),
            SDDL_REVISION_1,
            &mut descriptor,
            std::ptr::null_mut(),
        )
    };
    if converted == 0 || descriptor.is_null() {
        return Err(std::io::Error::last_os_error());
    }
    let attributes = SECURITY_ATTRIBUTES {
        nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: descriptor,
        bInheritHandle: 0,
    };
    let wide: Vec<u16> = path
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let made = unsafe { CreateDirectoryW(wide.as_ptr(), &attributes) };
    let problem = std::io::Error::last_os_error();
    unsafe { LocalFree(descriptor as HLOCAL) };
    if made == 0 { Err(problem) } else { Ok(()) }
}

fn staging_parent() -> PathBuf {
    #[cfg(feature = "test-hooks")]
    if let Some(root) = STAGING_ROOT.with(|slot| slot.borrow().clone()) {
        return root;
    }
    std::env::temp_dir()
}

fn unique_dir() -> PathBuf {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    staging_parent().join(format!(
        "ardia-import-{}-{n}-{}",
        std::process::id(),
        uuid::Uuid::new_v4()
    ))
}

impl Snapshot {
    pub fn from_bytes(bytes: &[u8], name: &str) -> Result<Snapshot, String> {
        let unopened = || format!("Couldn't open {name}");
        if bytes.is_empty() {
            return Err(unopened());
        }
        let size = i64::try_from(bytes.len()).map_err(|_| unopened())?;
        let buffer = unsafe { sqlite3_malloc64(bytes.len() as u64) }.cast::<u8>();
        if buffer.is_null() {
            return Err(unopened());
        }
        unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), buffer, bytes.len()) };
        let memory = CString::new(":memory:").map_err(|_| unopened())?;
        let mut db = std::ptr::null_mut();
        let status = unsafe {
            sqlite3_open_v2(
                memory.as_ptr(),
                &mut db,
                SQLITE_OPEN_READWRITE,
                std::ptr::null(),
            )
        };
        if status != SQLITE_OK {
            unsafe {
                std::ptr::write_bytes(buffer, 0, bytes.len());
                sqlite3_free(buffer.cast());
                sqlite3_close(db);
            }
            return Err(unopened());
        }
        let main = CString::new("main").map_err(|_| unopened())?;
        let status = unsafe {
            sqlite3_deserialize(
                db,
                main.as_ptr(),
                buffer,
                size,
                size,
                SQLITE_DESERIALIZE_FREEONCLOSE | SQLITE_DESERIALIZE_READONLY,
            )
        };
        if status != SQLITE_OK {
            unsafe { sqlite3_close(db) };
            return Err(unopened());
        }
        let snapshot = Snapshot { db, dir: None };
        let pragma = CString::new("PRAGMA temp_store=MEMORY").map_err(|_| unopened())?;
        let set = unsafe {
            sqlite3_exec(
                snapshot.db,
                pragma.as_ptr(),
                std::ptr::null(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            )
        };
        let mut store = None;
        let _ = snapshot.query("PRAGMA temp_store", |row| {
            store = row.int("temp_store");
            false
        });
        if set != SQLITE_OK || store != Some(2) {
            return Err(format!("Couldn't keep {name} in memory"));
        }
        Ok(snapshot)
    }

    pub fn in_memory(source: &Path, limit: u64) -> Result<Snapshot, String> {
        let name = source
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let read = |path: &Path| match super::read_regular(path, limit) {
            Ok(bytes) => Ok(Some(zeroize::Zeroizing::new(bytes))),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(format!("Couldn't read {name}: {e}")),
        };
        let main = read(source)?.ok_or_else(|| format!("{name} not found"))?;
        let wal = read(&PathBuf::from(format!("{}-wal", source.display())))?;
        let image = merged_image(&main, wal.as_deref().map(Vec::as_slice), limit)
            .ok_or_else(|| format!("{name} isn't a readable database"))?;
        Snapshot::from_bytes(&image, &name)
    }

    #[cfg(test)]
    pub(crate) fn on_disk(&self) -> bool {
        self.dir.is_some()
    }

    pub fn copying(source: &Path) -> Result<Snapshot, String> {
        Self::copying_inner(source, None)
    }

    pub fn copying_cancellable(source: &Path, cancel: &AtomicBool) -> Result<Snapshot, String> {
        Self::copying_inner(source, Some(cancel))
    }

    fn copying_inner(source: &Path, cancel: Option<&AtomicBool>) -> Result<Snapshot, String> {
        Self::copying_to(source, unique_dir(), cancel, |_| {})
    }

    fn copying_to(
        source: &Path,
        dir: PathBuf,
        cancel: Option<&AtomicBool>,
        mut on_chunk: impl FnMut(usize),
    ) -> Result<Snapshot, String> {
        if cancel.is_some_and(|c| c.load(Ordering::Acquire)) {
            return Err("The import was cancelled".into());
        }
        let name = source
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        if !source.is_file() {
            return Err(format!("{name} not found"));
        }
        private_dir(&dir).map_err(|e| format!("Couldn't copy {name}: {e}"))?;
        let copy = dir.join("db.sqlite");
        let copy_error = |e: std::io::Error| {
            if e.kind() == std::io::ErrorKind::Interrupted {
                "The import was cancelled".to_owned()
            } else {
                format!("Couldn't copy {name}: {e}")
            }
        };
        if let Err(e) = bounded_copy_chunks(source, &copy, DATABASE_BYTES, cancel, &mut on_chunk) {
            let _ = std::fs::remove_dir_all(&dir);
            return Err(copy_error(e));
        }
        for suffix in ["-wal", "-journal"] {
            let sibling = PathBuf::from(format!("{}{suffix}", source.display()));
            if std::fs::symlink_metadata(&sibling).is_ok()
                && let Err(e) = bounded_copy_chunks(
                    &sibling,
                    &PathBuf::from(format!("{}{suffix}", copy.display())),
                    DATABASE_BYTES,
                    cancel,
                    &mut on_chunk,
                )
                && e.kind() != std::io::ErrorKind::NotFound
            {
                let _ = std::fs::remove_dir_all(&dir);
                return Err(copy_error(e));
            }
        }
        if cancel.is_some_and(|c| c.load(Ordering::Acquire)) {
            let _ = std::fs::remove_dir_all(&dir);
            return Err("The import was cancelled".into());
        }
        let uri = CString::new(format!("file:{}?mode=ro", copy.display()))
            .map_err(|_| format!("Couldn't open {name}"))?;
        let mut db = std::ptr::null_mut();
        let status = unsafe {
            sqlite3_open_v2(
                uri.as_ptr(),
                &mut db,
                SQLITE_OPEN_READONLY | SQLITE_OPEN_URI,
                std::ptr::null(),
            )
        };
        if status != SQLITE_OK {
            let message = if db.is_null() {
                "open failed".to_owned()
            } else {
                unsafe {
                    CStr::from_ptr(sqlite3_errmsg(db))
                        .to_string_lossy()
                        .into_owned()
                }
            };
            unsafe { sqlite3_close(db) };
            let _ = std::fs::remove_dir_all(&dir);
            return Err(format!("Couldn't open {name}: {message}"));
        }
        unsafe { sqlite3_busy_timeout(db, 2000) };
        Ok(Snapshot { db, dir: Some(dir) })
    }

    pub fn table_exists(&self, table: &str) -> bool {
        self.try_table_exists(table).unwrap_or(false)
    }

    pub fn try_table_exists(&self, table: &str) -> Result<bool, String> {
        let mut found = false;
        let sql = format!(
            "SELECT name FROM sqlite_master WHERE type='table' AND name='{}'",
            table.replace('\'', "''")
        );
        self.query(&sql, |_| {
            found = true;
            false
        })?;
        Ok(found)
    }

    pub fn query(&self, sql: &str, each: impl FnMut(&Row<'_>) -> bool) -> Result<(), String> {
        self.query_inner(sql, None, each)
    }

    pub fn query_cancellable(
        &self,
        sql: &str,
        cancel: &AtomicBool,
        each: impl FnMut(&Row<'_>) -> bool,
    ) -> Result<(), String> {
        self.query_inner(sql, Some(cancel), each)
    }

    fn query_inner(
        &self,
        sql: &str,
        cancel: Option<&AtomicBool>,
        mut each: impl FnMut(&Row<'_>) -> bool,
    ) -> Result<(), String> {
        if cancel.is_some_and(|c| c.load(Ordering::Acquire)) {
            return Err("The import was cancelled".into());
        }
        let sql = CString::new(sql).map_err(|_| "bad query".to_owned())?;
        let mut stmt = std::ptr::null_mut();
        let status = unsafe {
            sqlite3_prepare_v2(self.db, sql.as_ptr(), -1, &mut stmt, std::ptr::null_mut())
        };
        if status != SQLITE_OK || stmt.is_null() {
            let message = unsafe {
                CStr::from_ptr(sqlite3_errmsg(self.db))
                    .to_string_lossy()
                    .into_owned()
            };
            unsafe { sqlite3_finalize(stmt) };
            return Err(message);
        }
        let count = unsafe { sqlite3_column_count(stmt) };
        let names: Vec<String> = (0..count)
            .map(|i| unsafe {
                let name = sqlite3_column_name(stmt, i);
                if name.is_null() {
                    String::new()
                } else {
                    CStr::from_ptr(name).to_string_lossy().into_owned()
                }
            })
            .collect();
        struct ProgressGuard(*mut RawDb);
        impl Drop for ProgressGuard {
            fn drop(&mut self) {
                unsafe {
                    sqlite3_progress_handler(self.0, 0, None, std::ptr::null_mut());
                }
            }
        }
        let _progress = cancel.map(|cancel| {
            unsafe {
                sqlite3_progress_handler(
                    self.db,
                    PROGRESS_STEP_OPS,
                    Some(cancel_progress),
                    (cancel as *const AtomicBool).cast::<c_void>().cast_mut(),
                );
            }
            ProgressGuard(self.db)
        });
        let result = loop {
            match unsafe { sqlite3_step(stmt) } {
                SQLITE_ROW => {
                    if !each(&Row {
                        stmt,
                        names: &names,
                    }) {
                        break Ok(());
                    }
                }
                SQLITE_DONE => break Ok(()),
                SQLITE_INTERRUPT => break Err("The import was cancelled".into()),
                _ => {
                    break Err(unsafe {
                        CStr::from_ptr(sqlite3_errmsg(self.db))
                            .to_string_lossy()
                            .into_owned()
                    });
                }
            }
        };
        drop(_progress);
        unsafe { sqlite3_finalize(stmt) };
        result
    }
}

fn be_word(bytes: &[u8], at: usize) -> u32 {
    u32::from_be_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]])
}

fn wal_word(bytes: &[u8], at: usize, big: bool) -> u32 {
    let word = [bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]];
    if big {
        u32::from_be_bytes(word)
    } else {
        u32::from_le_bytes(word)
    }
}

fn wal_checksum(bytes: &[u8], from: usize, to: usize, big: bool, start: (u32, u32)) -> (u32, u32) {
    let (mut s0, mut s1) = start;
    let mut at = from;
    while at + 8 <= to {
        s0 = s0.wrapping_add(wal_word(bytes, at, big)).wrapping_add(s1);
        s1 = s1
            .wrapping_add(wal_word(bytes, at + 4, big))
            .wrapping_add(s0);
        at += 8;
    }
    (s0, s1)
}

fn merged_image(
    main: &[u8],
    wal: Option<&[u8]>,
    limit: u64,
) -> Option<zeroize::Zeroizing<Vec<u8>>> {
    const HEADER: usize = 32;
    const FRAME: usize = 24;
    if main.len() < 100 || &main[..16] != b"SQLite format 3\0" {
        return None;
    }
    let page = match u16::from_be_bytes([main[16], main[17]]) {
        1 => 65_536,
        size => usize::from(size),
    };
    if !(512..=65_536).contains(&page)
        || !page.is_power_of_two()
        || !main.len().is_multiple_of(page)
    {
        return None;
    }
    let mut pages: std::collections::HashMap<usize, &[u8]> = main
        .chunks(page)
        .enumerate()
        .map(|(index, bytes)| (index + 1, bytes))
        .collect();
    let mut count = main.len() / page;
    if let Some(wal) = wal.filter(|wal| wal.len() >= HEADER) {
        let magic = be_word(wal, 0);
        let big = magic == 0x377F_0683;
        let mut sum = wal_checksum(wal, 0, 24, big, (0, 0));
        if (magic == 0x377F_0682 || big)
            && be_word(wal, 8) as usize == page
            && sum == (be_word(wal, 24), be_word(wal, 28))
        {
            let salt = &wal[16..24];
            let mut pending: std::collections::HashMap<usize, &[u8]> = Default::default();
            let mut at = HEADER;
            while at + FRAME + page <= wal.len() && &wal[at + 8..at + 16] == salt {
                sum = wal_checksum(wal, at, at + 8, big, sum);
                sum = wal_checksum(wal, at + FRAME, at + FRAME + page, big, sum);
                if sum != (be_word(wal, at + 16), be_word(wal, at + 20)) {
                    break;
                }
                let number = be_word(wal, at) as usize;
                if number == 0 {
                    break;
                }
                pending.insert(number, &wal[at + FRAME..at + FRAME + page]);
                let commit = be_word(wal, at + 4) as usize;
                if commit > 0 {
                    pages.extend(pending.drain());
                    count = commit;
                }
                at += FRAME + page;
            }
        }
    }
    if count == 0 || (count as u64).saturating_mul(page as u64) > limit {
        return None;
    }
    let mut image = zeroize::Zeroizing::new(Vec::with_capacity(count * page));
    for number in 1..=count {
        image.extend_from_slice(pages.get(&number)?);
    }
    image[18] = 1;
    image[19] = 1;
    Some(image)
}

impl Drop for Snapshot {
    fn drop(&mut self) {
        if self.dir.is_none()
            && let Ok(main) = CString::new("main")
        {
            let mut size = 0i64;
            let bytes = unsafe {
                sqlite3_serialize(self.db, main.as_ptr(), &mut size, SQLITE_SERIALIZE_NOCOPY)
            };
            if !bytes.is_null() && size > 0 {
                let plain = unsafe { std::slice::from_raw_parts_mut(bytes, size as usize) };
                zeroize::Zeroize::zeroize(plain);
            }
        }
        unsafe { sqlite3_close(self.db) };
        if let Some(dir) = &self.dir {
            let _ = std::fs::remove_dir_all(dir);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixture;

    #[test]
    fn a_snapshot_reads_a_copy_and_leaves_the_source_alone() {
        let source = fixture("home/Library/Safari/History.db");
        let before = std::fs::read(&source).unwrap();
        let db = Snapshot::copying(&source).unwrap();
        assert!(db.table_exists("history_items"));
        assert!(!db.table_exists("nope"));
        let mut rows = 0;
        db.query("SELECT url FROM history_items", |row| {
            rows += 1;
            row.text("url").is_some()
        })
        .unwrap();
        assert!(rows > 0);
        drop(db);
        assert_eq!(std::fs::read(&source).unwrap(), before);
        assert!(Snapshot::copying(&fixture("nope.db")).is_err());
    }

    #[cfg(windows)]
    #[test]
    fn a_copied_database_folder_grants_only_its_owner_on_windows() {
        use std::os::windows::ffi::OsStrExt;

        use windows_sys::Win32::Foundation::{HLOCAL, LocalFree};
        use windows_sys::Win32::Security::Authorization::{
            ConvertSecurityDescriptorToStringSecurityDescriptorW, GetNamedSecurityInfoW,
            SDDL_REVISION_1, SE_FILE_OBJECT,
        };
        use windows_sys::Win32::Security::{DACL_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR};

        let profile = tempfile::tempdir().unwrap();
        let source = profile.path().join("Login Data");
        std::fs::copy(fixture("home/Library/Safari/History.db"), &source).unwrap();
        let snapshot = Snapshot::copying(&source).unwrap();
        let dir = snapshot.dir.clone().expect("a copy on disk");
        let wide: Vec<u16> = dir
            .as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        let mut descriptor: PSECURITY_DESCRIPTOR = std::ptr::null_mut();
        let read = unsafe {
            GetNamedSecurityInfoW(
                wide.as_ptr(),
                SE_FILE_OBJECT,
                DACL_SECURITY_INFORMATION,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                &mut descriptor,
            )
        };
        assert_eq!(read, 0, "the folder's DACL reads back");
        let mut text: *mut u16 = std::ptr::null_mut();
        let mut length = 0u32;
        let converted = unsafe {
            ConvertSecurityDescriptorToStringSecurityDescriptorW(
                descriptor,
                SDDL_REVISION_1,
                DACL_SECURITY_INFORMATION,
                &mut text,
                &mut length,
            )
        };
        assert_ne!(converted, 0);
        let sddl = String::from_utf16_lossy(unsafe {
            std::slice::from_raw_parts(text, length.saturating_sub(1) as usize)
        });
        unsafe {
            LocalFree(text as HLOCAL);
            LocalFree(descriptor as HLOCAL);
        }
        assert!(sddl.starts_with("D:P"), "{sddl}");
        assert_eq!(sddl.matches("(A;").count(), 1, "{sddl}");
        assert!(sddl.contains(";;;OW)"), "{sddl}");
    }

    #[cfg(unix)]
    #[test]
    fn a_copied_database_is_private_to_this_user() {
        use std::os::unix::fs::PermissionsExt;
        let profile = tempfile::tempdir().unwrap();
        let source = profile.path().join("Login Data");
        std::fs::copy(fixture("home/Library/Safari/History.db"), &source).unwrap();
        let snapshot = Snapshot::copying(&source).unwrap();
        let dir = snapshot.dir.clone().expect("a copy on disk");
        let mode =
            |path: &std::path::Path| std::fs::metadata(path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&dir), 0o700);
        assert_eq!(mode(&dir.join("db.sqlite")), 0o600);
    }

    #[cfg(unix)]
    #[test]
    fn a_database_or_its_sidecar_linked_out_of_the_profile_is_not_read() {
        let outside = tempfile::tempdir().unwrap();
        let profile = tempfile::tempdir().unwrap();
        let secret = outside.path().join("elsewhere.db");
        std::fs::copy(fixture("home/Library/Safari/History.db"), &secret).unwrap();
        let linked = profile.path().join("History.db");
        std::os::unix::fs::symlink(&secret, &linked).unwrap();
        assert!(Snapshot::copying(&linked).is_err());
        assert!(Snapshot::in_memory(&linked, 1 << 30).is_err());

        let real = profile.path().join("Real.db");
        std::fs::copy(fixture("home/Library/Safari/History.db"), &real).unwrap();
        std::os::unix::fs::symlink(&secret, profile.path().join("Real.db-wal")).unwrap();
        assert!(Snapshot::copying(&real).is_err());
        assert!(Snapshot::in_memory(&real, 1 << 30).is_err());
        std::fs::remove_file(profile.path().join("Real.db-wal")).unwrap();
        assert!(Snapshot::copying(&real).is_ok());
        assert!(Snapshot::in_memory(&real, 1 << 30).is_ok());
    }

    #[test]
    fn a_database_held_in_memory_is_never_written_to_disk() {
        let bytes = std::fs::read(fixture("home/Library/Safari/History.db")).unwrap();
        let db = Snapshot::from_bytes(&bytes, "History.db").unwrap();
        assert!(!db.on_disk());
        let mut rows = 0;
        db.query("SELECT url FROM history_items", |_| {
            rows += 1;
            true
        })
        .unwrap();
        assert!(rows > 0);
        assert!(Snapshot::from_bytes(b"", "empty").is_err());
    }

    #[test]
    fn cancelling_mid_copy_stops_chunked_copy_and_cleans_up_temp_dir() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("large.db");
        std::fs::write(&source, vec![0x5Au8; COPY_CHUNK_BYTES * 4]).unwrap();
        let staging = dir.path().join("staging-main");
        let cancel = AtomicBool::new(false);
        let mut chunks = 0usize;
        let error = Snapshot::copying_to(&source, staging.clone(), Some(&cancel), |bytes| {
            chunks += 1;
            assert_eq!(bytes, COPY_CHUNK_BYTES);
            assert!(staging.join("db.sqlite").exists());
            cancel.store(true, Ordering::Release);
        })
        .err()
        .unwrap();
        assert_eq!(error, "The import was cancelled");
        assert_eq!(chunks, 1);
        assert!(!staging.exists());

        let small = dir.path().join("with-wal.db");
        std::fs::copy(fixture("home/Library/Safari/History.db"), &small).unwrap();
        std::fs::write(
            dir.path().join("with-wal.db-wal"),
            vec![0xA5u8; COPY_CHUNK_BYTES * 4],
        )
        .unwrap();
        let wal_staging = dir.path().join("staging-wal");
        let wal_cancel = AtomicBool::new(false);
        let mut wal_chunks = 0usize;
        let wal_error =
            Snapshot::copying_to(&small, wal_staging.clone(), Some(&wal_cancel), |_| {
                wal_chunks += 1;
                if wal_staging.join("db.sqlite-wal").exists() {
                    wal_cancel.store(true, Ordering::Release);
                }
            })
            .err()
            .unwrap();
        assert_eq!(wal_error, "The import was cancelled");
        assert!(wal_chunks < 5);
        assert!(!wal_staging.exists());
    }

    #[test]
    fn cancelling_during_order_by_interrupts_query_and_clears_progress_handler() {
        use std::sync::Arc;
        use std::sync::atomic::AtomicUsize;

        let dir = tempfile::tempdir().unwrap();
        let staging = dir.path().join("staging-query");
        let db = Snapshot::copying_to(
            &fixture("home/Library/Safari/History.db"),
            staging.clone(),
            None,
            |_| {},
        )
        .unwrap();
        assert!(staging.exists());

        let hits = Arc::new(AtomicUsize::new(0));
        let hook_hits = Arc::clone(&hits);
        let mut rows = 0usize;
        let result = {
            let cancel = AtomicBool::new(false);
            with_progress_hook(
                move |flag| {
                    if hook_hits.fetch_add(1, Ordering::Relaxed) >= 1 {
                        flag.store(true, Ordering::Release);
                    }
                },
                || {
                    db.query_cancellable(
                        "WITH RECURSIVE n(x) AS (SELECT 1 UNION ALL SELECT x + 1 FROM n WHERE x < 50000) \
                         SELECT x FROM n ORDER BY (x * 2654435761) % 50000",
                        &cancel,
                        |_| {
                            rows += 1;
                            true
                        },
                    )
                },
            )
        };
        assert_eq!(result.unwrap_err(), "The import was cancelled");
        assert_eq!(rows, 0);
        assert!(hits.load(Ordering::Relaxed) >= 2);

        let after_hits = Arc::new(AtomicUsize::new(0));
        let hook_after = Arc::clone(&after_hits);
        let mut after_rows = 0usize;
        with_progress_hook(
            move |_| {
                hook_after.fetch_add(1, Ordering::Relaxed);
            },
            || {
                db.query(
                    "WITH RECURSIVE n(x) AS (SELECT 1 UNION ALL SELECT x + 1 FROM n WHERE x < 2000) \
                     SELECT x FROM n ORDER BY (x * 2654435761) % 2000",
                    |_| {
                        after_rows += 1;
                        true
                    },
                )
            },
        )
        .unwrap();
        assert_eq!(after_rows, 2000);
        assert_eq!(after_hits.load(Ordering::Relaxed), 0);

        drop(db);
        assert!(!staging.exists());
    }
}
