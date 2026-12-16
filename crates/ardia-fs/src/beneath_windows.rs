use std::ffi::OsString;
use std::fs::{File, OpenOptions};
use std::io::{self, Error, ErrorKind, Read, Write};
use std::os::windows::ffi::OsStringExt;
use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
use std::os::windows::io::{AsRawHandle, FromRawHandle};
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};
use std::time::SystemTime;

use windows_sys::Wdk::Foundation::OBJECT_ATTRIBUTES;
use windows_sys::Wdk::Storage::FileSystem as nt;
use windows_sys::Win32::Foundation as win;
use windows_sys::Win32::Storage::FileSystem as fs;
use windows_sys::Win32::System::IO::IO_STATUS_BLOCK;

use crate::fs_modes::{EntryKind, EntryStamp};
pub use crate::is_cloud_placeholder_attributes;

const READ_DIRECTORY: u32 = fs::FILE_LIST_DIRECTORY | fs::FILE_TRAVERSE | fs::FILE_READ_ATTRIBUTES;
const SHARING: u32 = fs::FILE_SHARE_READ | fs::FILE_SHARE_WRITE | fs::FILE_SHARE_DELETE;
const MAX_NAME: usize = 255;
const STAGED_WRITE_PREFIX: &str = ".replace-";

pub fn is_staged_write(name: &str) -> bool {
    name.strip_prefix(STAGED_WRITE_PREFIX).is_some_and(|rest| {
        rest.len() == 32
            && rest
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
    })
}

pub struct Folder {
    file: File,
    listing: parking_lot::Mutex<()>,
}

fn name_utf16(name: &str) -> io::Result<Vec<u16>> {
    let units: Vec<_> = name.encode_utf16().collect();
    if units.is_empty()
        || units.len() > MAX_NAME
        || name.ends_with(['.', ' '])
        || name
            .chars()
            .any(|c| c.is_ascii_control() || r#"/\:<>"|?*"#.contains(c))
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "not a plain file name",
        ));
    }
    Ok(units)
}

fn nt_status(status: win::NTSTATUS) -> io::Result<()> {
    if status < 0 {
        Err(io::Error::from_raw_os_error(
            unsafe { win::RtlNtStatusToDosError(status) } as i32,
        ))
    } else {
        Ok(())
    }
}

fn absent<T>(outcome: io::Result<T>) -> io::Result<Option<T>> {
    match outcome {
        Ok(value) => Ok(Some(value)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

fn contents(mut file: File, limit: usize) -> io::Result<Vec<u8>> {
    if file.metadata()?.len() > limit as u64 {
        return Err(io::ErrorKind::FileTooLarge.into());
    }
    let mut data = Vec::new();
    (&mut file)
        .take((limit as u64).saturating_add(1))
        .read_to_end(&mut data)?;
    if data.len() > limit {
        return Err(io::ErrorKind::FileTooLarge.into());
    }
    Ok(data)
}

const IO_REPARSE_TAG_CLOUD: u32 = 0x9000_001A;
const CLOUD_TAG_VARIANT_BITS: u32 = 0x0000_F000;

pub use crate::windows_cloud::{hydrate_cloud_placeholder, is_cloud_placeholder};

pub(crate) fn is_cloud_placeholder_tag(tag: u32) -> bool {
    tag & !CLOUD_TAG_VARIANT_BITS == IO_REPARSE_TAG_CLOUD
}

pub(crate) fn reparse_tag(file: &File) -> io::Result<Option<u32>> {
    let mut info = fs::FILE_ATTRIBUTE_TAG_INFO::default();
    if unsafe {
        fs::GetFileInformationByHandleEx(
            file.as_raw_handle(),
            fs::FileAttributeTagInfo,
            (&raw mut info).cast(),
            size_of::<fs::FILE_ATTRIBUTE_TAG_INFO>() as u32,
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    Ok((info.FileAttributes & fs::FILE_ATTRIBUTE_REPARSE_POINT != 0).then_some(info.ReparseTag))
}

pub(crate) fn checked_file(file: File) -> io::Result<File> {
    if unsafe { fs::GetFileType(file.as_raw_handle()) } != fs::FILE_TYPE_DISK
        || reparse_tag(&file)?.is_some_and(|tag| !is_cloud_placeholder_tag(tag))
    {
        return Err(Error::new(ErrorKind::InvalidData, "not a real disk entry"));
    }
    Ok(file)
}

pub fn ours(file: &File) -> bool {
    use crate::windows_identity::{current_default_owner, current_user};
    let accepted: Vec<Vec<u8>> = [current_user(), current_default_owner()]
        .into_iter()
        .flatten()
        .collect();
    owned_by_any(file, &accepted)
}

fn owned_by_any(file: &File, accepted: &[Vec<u8>]) -> bool {
    use windows_sys::Win32::Security::Authorization::{GetSecurityInfo, SE_FILE_OBJECT};
    use windows_sys::Win32::Security::{EqualSid, OWNER_SECURITY_INFORMATION};
    if accepted.is_empty() {
        return false;
    }
    let mut owner = null_mut();
    let mut descriptor = null_mut();
    let status = unsafe {
        GetSecurityInfo(
            file.as_raw_handle(),
            SE_FILE_OBJECT,
            OWNER_SECURITY_INFORMATION,
            &mut owner,
            null_mut(),
            null_mut(),
            null_mut(),
            &mut descriptor,
        )
    };
    let same = status == 0
        && !owner.is_null()
        && accepted
            .iter()
            .any(|sid| unsafe { EqualSid(owner, sid.as_ptr().cast_mut().cast()) } != 0);
    if !descriptor.is_null() {
        unsafe { win::LocalFree(descriptor) };
    }
    same
}

const TRUSTED_SIDS: [&str; 3] = [
    "S-1-5-18",
    "S-1-5-32-544",
    "S-1-5-80-956008885-3418522649-1831038044-1853292631-2271478464",
];
const ACE_ALLOWED: u8 = 0x0;
const ACE_ALLOWED_COMPOUND: u8 = 0x4;
const ACE_ALLOWED_OBJECT: u8 = 0x5;
const ACE_ALLOWED_CALLBACK: u8 = 0x9;
const ACE_ALLOWED_CALLBACK_OBJECT: u8 = 0xB;
const ACE_INHERIT_ONLY: u8 = 0x8;
const OBJECT_TYPE_PRESENT: u32 = 0x1;
const INHERITED_OBJECT_TYPE_PRESENT: u32 = 0x2;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Grantee {
    At(usize),
    Anyone,
}

fn word(ace: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(ace.get(at..at + 4)?.try_into().ok()?))
}

pub fn ace_grantee(ace: &[u8], rights: u32, counting_inherited: bool) -> Option<Grantee> {
    let (&kind, &flags) = (ace.first()?, ace.get(1)?);
    if !matches!(
        kind,
        ACE_ALLOWED
            | ACE_ALLOWED_COMPOUND
            | ACE_ALLOWED_OBJECT
            | ACE_ALLOWED_CALLBACK
            | ACE_ALLOWED_CALLBACK_OBJECT
    ) {
        return None;
    }
    if flags & ACE_INHERIT_ONLY != 0 && !counting_inherited {
        return None;
    }
    let Some(mask) = word(ace, 4) else {
        return Some(Grantee::Anyone);
    };
    if file_rights(mask) & rights == 0 {
        return None;
    }
    let sid_at = match kind {
        ACE_ALLOWED | ACE_ALLOWED_CALLBACK => 8,
        ACE_ALLOWED_OBJECT | ACE_ALLOWED_CALLBACK_OBJECT => {
            let Some(present) = word(ace, 8) else {
                return Some(Grantee::Anyone);
            };
            12 + 16 * usize::from(present & OBJECT_TYPE_PRESENT != 0)
                + 16 * usize::from(present & INHERITED_OBJECT_TYPE_PRESENT != 0)
        }
        _ => return Some(Grantee::Anyone),
    };
    let sid_length = ace.get(sid_at + 1).map(|count| 8 + 4 * usize::from(*count));
    match sid_length {
        Some(length) if sid_at + length <= ace.len() => Some(Grantee::At(sid_at)),
        _ => Some(Grantee::Anyone),
    }
}
pub const FOLDER_CHANGES: u32 = fs::FILE_ADD_FILE
    | fs::FILE_ADD_SUBDIRECTORY
    | fs::FILE_DELETE_CHILD
    | fs::DELETE
    | fs::WRITE_DAC
    | fs::WRITE_OWNER;
pub const ANCESTOR_CHANGES: u32 =
    fs::FILE_DELETE_CHILD | fs::DELETE | fs::WRITE_DAC | fs::WRITE_OWNER;

fn file_rights(mask: u32) -> u32 {
    let mut rights = mask;
    if rights & win::GENERIC_ALL != 0 {
        rights |= fs::FILE_ALL_ACCESS;
    }
    if rights & win::GENERIC_WRITE != 0 {
        rights |= fs::FILE_GENERIC_WRITE;
    }
    rights
}

struct LocalSid(windows_sys::Win32::Security::PSID);

impl Drop for LocalSid {
    fn drop(&mut self) {
        unsafe { win::LocalFree(self.0) };
    }
}

fn well_known(text: &str) -> Option<LocalSid> {
    use windows_sys::Win32::Security::Authorization::ConvertStringSidToSidW;
    let wide: Vec<u16> = text.encode_utf16().chain([0]).collect();
    let mut sid = null_mut();
    (unsafe { ConvertStringSidToSidW(wide.as_ptr(), &mut sid) } != 0 && !sid.is_null())
        .then_some(LocalSid(sid))
}

pub fn owned_by_us_or_the_system(file: &File) -> bool {
    use windows_sys::Win32::Security::Authorization::{GetSecurityInfo, SE_FILE_OBJECT};
    use windows_sys::Win32::Security::{EqualSid, OWNER_SECURITY_INFORMATION};
    if ours(file) {
        return true;
    }
    let known: Vec<LocalSid> = TRUSTED_SIDS
        .iter()
        .filter_map(|sid| well_known(sid))
        .collect();
    let mut owner = null_mut();
    let mut descriptor = null_mut();
    let status = unsafe {
        GetSecurityInfo(
            file.as_raw_handle(),
            SE_FILE_OBJECT,
            OWNER_SECURITY_INFORMATION,
            &mut owner,
            null_mut(),
            null_mut(),
            null_mut(),
            &mut descriptor,
        )
    };
    let trusted = status == 0
        && !owner.is_null()
        && known
            .iter()
            .any(|known| unsafe { EqualSid(owner, known.0) } != 0);
    if !descriptor.is_null() {
        unsafe { win::LocalFree(descriptor) };
    }
    trusted
}

pub fn open_for_security(path: &Path) -> io::Result<File> {
    checked_file(
        OpenOptions::new()
            .access_mode(fs::READ_CONTROL | fs::FILE_READ_ATTRIBUTES)
            .share_mode(SHARING)
            .custom_flags(fs::FILE_FLAG_BACKUP_SEMANTICS)
            .open(path)?,
    )
}

pub fn others_may_change(file: &File, rights: u32, counting_inherited: bool) -> bool {
    use crate::windows_identity::{current_default_owner, current_user};
    use windows_sys::Win32::Security::Authorization::{GetSecurityInfo, SE_FILE_OBJECT};
    use windows_sys::Win32::Security::{
        ACE_HEADER, ACL, ACL_SIZE_INFORMATION, AclSizeInformation, DACL_SECURITY_INFORMATION,
        EqualSid, GetAce, GetAclInformation,
    };
    let ours: Vec<Vec<u8>> = [current_user(), current_default_owner()]
        .into_iter()
        .flatten()
        .collect();
    let known: Vec<LocalSid> = TRUSTED_SIDS
        .iter()
        .filter_map(|sid| well_known(sid))
        .collect();
    let mut dacl: *mut ACL = null_mut();
    let mut descriptor = null_mut();
    let status = unsafe {
        GetSecurityInfo(
            file.as_raw_handle(),
            SE_FILE_OBJECT,
            DACL_SECURITY_INFORMATION,
            null_mut(),
            null_mut(),
            &mut dacl,
            null_mut(),
            &mut descriptor,
        )
    };
    let free = |descriptor: *mut std::ffi::c_void| {
        if !descriptor.is_null() {
            unsafe { win::LocalFree(descriptor) };
        }
    };
    if status != 0 || dacl.is_null() {
        free(descriptor);
        return true;
    }
    let mut size: ACL_SIZE_INFORMATION = unsafe { std::mem::zeroed() };
    if unsafe {
        GetAclInformation(
            dacl,
            (&raw mut size).cast(),
            size_of::<ACL_SIZE_INFORMATION>() as u32,
            AclSizeInformation,
        )
    } == 0
    {
        free(descriptor);
        return true;
    }
    let mut granted = false;
    for index in 0..size.AceCount {
        let mut ace = null_mut();
        if unsafe { GetAce(dacl, index, &mut ace) } == 0 || ace.is_null() {
            granted = true;
            break;
        }
        let header = unsafe { *(ace as *const ACE_HEADER) };
        let bytes =
            unsafe { std::slice::from_raw_parts(ace as *const u8, usize::from(header.AceSize)) };
        let sid = match ace_grantee(bytes, rights, counting_inherited) {
            None => continue,
            Some(Grantee::Anyone) => {
                granted = true;
                break;
            }
            Some(Grantee::At(offset)) => bytes[offset..].as_ptr().cast_mut().cast(),
        };
        let trusted = ours
            .iter()
            .any(|ours| unsafe { EqualSid(sid, ours.as_ptr().cast_mut().cast()) } != 0)
            || known
                .iter()
                .any(|known| unsafe { EqualSid(sid, known.0) } != 0);
        if !trusted {
            granted = true;
            break;
        }
    }
    free(descriptor);
    granted
}

pub fn file_identity(file: &File) -> io::Result<(u64, u128)> {
    let mut info = fs::FILE_ID_INFO::default();
    if unsafe {
        fs::GetFileInformationByHandleEx(
            file.as_raw_handle(),
            fs::FileIdInfo,
            (&raw mut info).cast(),
            size_of::<fs::FILE_ID_INFO>() as u32,
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    Ok((
        info.VolumeSerialNumber,
        u128::from_le_bytes(info.FileId.Identifier),
    ))
}

pub fn file_stamp(file: &File) -> io::Result<EntryStamp> {
    let meta = file.metadata()?;
    let (volume, id) = file_identity(file)?;
    let mut basic: fs::FILE_BASIC_INFO = unsafe { std::mem::zeroed() };
    if unsafe {
        fs::GetFileInformationByHandleEx(
            file.as_raw_handle(),
            fs::FileBasicInfo,
            (&raw mut basic).cast(),
            size_of::<fs::FILE_BASIC_INFO>() as u32,
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    let modified = meta
        .modified()
        .ok()
        .and_then(|at| at.duration_since(std::time::UNIX_EPOCH).ok())
        .unwrap_or_default();
    let kind = if meta.is_dir() {
        EntryKind::Folder
    } else if meta.is_file() {
        EntryKind::File
    } else {
        EntryKind::Other
    };
    Ok(EntryStamp {
        kind,
        writable: meta.is_file() && !meta.permissions().readonly(),
        executable: None,
        stamp: [
            volume,
            id as u64,
            (id >> 64) as u64,
            meta.len(),
            modified.as_secs(),
            u64::from(modified.subsec_nanos()),
            basic.ChangeTime as u64,
            u64::from(meta.file_attributes()),
            u64::from(crate::fs_modes::mode_of(&meta)),
        ],
    })
}

pub fn file_path(file: &File) -> io::Result<PathBuf> {
    let mut path = vec![0u16; 32768];
    let len = unsafe {
        fs::GetFinalPathNameByHandleW(
            file.as_raw_handle(),
            path.as_mut_ptr(),
            path.len() as u32,
            0,
        )
    } as usize;
    if len == 0 {
        return Err(io::Error::last_os_error());
    }
    if len >= path.len() {
        return Err(io::ErrorKind::InvalidData.into());
    }
    Ok(PathBuf::from(OsString::from_wide(&path[..len])))
}

impl Folder {
    fn new(file: File) -> Self {
        Self {
            file,
            listing: parking_lot::Mutex::new(()),
        }
    }

    fn open_root(path: &Path, chosen: bool, owner: bool) -> io::Result<Self> {
        if !path.is_absolute() {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let flags = fs::FILE_FLAG_BACKUP_SEMANTICS
            | if chosen {
                0
            } else {
                fs::FILE_FLAG_OPEN_REPARSE_POINT
            };
        let file = checked_file(
            OpenOptions::new()
                .access_mode(READ_DIRECTORY | if owner { fs::READ_CONTROL } else { 0 })
                .share_mode(SHARING)
                .custom_flags(flags)
                .open(path)?,
        )?;
        if !file.metadata()?.is_dir() {
            return Err(io::ErrorKind::NotADirectory.into());
        }
        if owner && !ours(&file) {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        Ok(Self::new(file))
    }

    pub fn open(path: &Path) -> io::Result<Self> {
        Self::open_root(path, false, true)
    }

    pub fn open_read_only(path: &Path) -> io::Result<Self> {
        Self::open_root(path, false, false)
    }

    pub fn open_chosen(path: &Path) -> io::Result<Self> {
        Self::open_root(path, true, false)
    }

    pub fn path(&self) -> io::Result<PathBuf> {
        file_path(&self.file)
    }

    pub fn stamp(&self) -> io::Result<EntryStamp> {
        file_stamp(&self.file)
    }

    pub fn entry_stamp(&self, name: &str) -> io::Result<Option<EntryStamp>> {
        absent(self.entry(name, fs::FILE_READ_ATTRIBUTES, nt::FILE_OPEN, 0))?
            .map(|file| file_stamp(&file))
            .transpose()
    }

    pub fn identity(&self) -> io::Result<(u64, u128)> {
        file_identity(&self.file)
    }

    pub fn pinned(&self) -> io::Result<File> {
        self.file.try_clone()
    }

    pub fn id(&self) -> io::Result<String> {
        let (volume, id) = self.identity()?;
        Ok(format!("{volume}:{id}"))
    }

    fn entry(&self, name: &str, access: u32, disposition: u32, kind: u32) -> io::Result<File> {
        let file = self.open_entry(name, access, disposition, kind)?;
        if disposition != nt::FILE_OPEN
            || file.metadata()?.is_dir()
            || !reparse_tag(&file)?.is_some_and(is_cloud_placeholder_tag)
        {
            return Ok(file);
        }
        let placeholder = file_identity(&file)?;
        let reopened = unsafe {
            fs::ReOpenFile(
                file.as_raw_handle(),
                access | fs::SYNCHRONIZE | fs::FILE_READ_ATTRIBUTES,
                SHARING,
                0,
            )
        };
        if reopened.is_null() || reopened == win::INVALID_HANDLE_VALUE {
            return Err(io::Error::last_os_error());
        }
        let hydrating = unsafe { File::from_raw_handle(reopened) };
        if file_identity(&hydrating)? != placeholder {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "the entry changed while it was opened",
            ));
        }
        Ok(hydrating)
    }

    fn open_entry_raw(
        &self,
        name: &str,
        access: u32,
        disposition: u32,
        kind: u32,
    ) -> io::Result<File> {
        let mut name = name_utf16(name)?;
        let byte_len = (2 * name.len()) as u16;
        let name = win::UNICODE_STRING {
            Length: byte_len,
            MaximumLength: byte_len,
            Buffer: name.as_mut_ptr(),
        };
        let attributes = OBJECT_ATTRIBUTES {
            Length: size_of::<OBJECT_ATTRIBUTES>() as u32,
            RootDirectory: self.file.as_raw_handle(),
            ObjectName: &name,
            Attributes: win::OBJ_CASE_INSENSITIVE | win::OBJ_DONT_REPARSE,
            ..Default::default()
        };
        let mut handle = null_mut();
        let mut result = IO_STATUS_BLOCK::default();
        nt_status(unsafe {
            nt::NtCreateFile(
                &mut handle,
                access | fs::SYNCHRONIZE | fs::FILE_READ_ATTRIBUTES,
                &attributes,
                &mut result,
                null(),
                fs::FILE_ATTRIBUTE_NORMAL,
                SHARING,
                disposition,
                nt::FILE_SYNCHRONOUS_IO_NONALERT | nt::FILE_OPEN_REPARSE_POINT | kind,
                null(),
                0,
            )
        })?;
        Ok(unsafe { File::from_raw_handle(handle) })
    }

    fn open_entry(&self, name: &str, access: u32, disposition: u32, kind: u32) -> io::Result<File> {
        checked_file(self.open_entry_raw(name, access, disposition, kind)?)
    }

    pub fn folder_at(&self, name: &str) -> io::Result<Self> {
        self.entry(name, READ_DIRECTORY, nt::FILE_OPEN, nt::FILE_DIRECTORY_FILE)
            .map(Self::new)
    }

    pub fn create_folder(&self, name: &str) -> io::Result<()> {
        self.entry(
            name,
            READ_DIRECTORY,
            nt::FILE_OPEN_IF,
            nt::FILE_DIRECTORY_FILE,
        )
        .map(drop)
    }

    pub fn create_folder_new(&self, name: &str) -> io::Result<Self> {
        self.entry(
            name,
            READ_DIRECTORY,
            nt::FILE_CREATE,
            nt::FILE_DIRECTORY_FILE,
        )
        .map(Self::new)
    }

    pub fn open_regular(&self, name: &str) -> io::Result<File> {
        self.entry(
            name,
            fs::FILE_GENERIC_READ,
            nt::FILE_OPEN,
            nt::FILE_NON_DIRECTORY_FILE,
        )
    }

    pub fn create_regular(&self, name: &str) -> io::Result<File> {
        self.entry(
            name,
            fs::FILE_GENERIC_WRITE,
            nt::FILE_CREATE,
            nt::FILE_NON_DIRECTORY_FILE,
        )
    }

    pub fn append(&self, name: &str) -> io::Result<File> {
        self.entry(
            name,
            fs::FILE_APPEND_DATA,
            nt::FILE_OPEN_IF,
            nt::FILE_NON_DIRECTORY_FILE,
        )
    }

    pub fn read_bounded(&self, name: &str, limit: usize) -> io::Result<Option<Vec<u8>>> {
        absent(self.open_regular(name))?
            .map(|file| contents(file, limit))
            .transpose()
    }

    pub fn read_path_bounded(&self, relative: &str, limit: usize) -> io::Result<Option<Vec<u8>>> {
        let mut parts = relative.rsplitn(2, '/');
        let name = parts.next().unwrap_or_default();
        let mut folder = None;
        if let Some(parent) = parts.next() {
            for part in parent.split('/') {
                let Some(next) = absent(folder.as_ref().unwrap_or(self).folder_at(part))? else {
                    return Ok(None);
                };
                folder = Some(next);
            }
        }
        folder.as_ref().unwrap_or(self).read_bounded(name, limit)
    }

    pub fn metadata_at(&self, name: &str) -> io::Result<Option<std::fs::Metadata>> {
        absent(self.entry(name, fs::FILE_READ_ATTRIBUTES, nt::FILE_OPEN, 0))?
            .map(|file| file.metadata())
            .transpose()
    }

    pub fn regular_size(&self, name: &str) -> io::Result<Option<u64>> {
        Ok(self
            .metadata_at(name)?
            .filter(std::fs::Metadata::is_file)
            .map(|m| m.len()))
    }

    pub fn regular_modified(&self, name: &str) -> io::Result<Option<SystemTime>> {
        self.metadata_at(name)?
            .filter(std::fs::Metadata::is_file)
            .map(|m| m.modified())
            .transpose()
    }

    fn query_names(&self, strict: bool, limit: usize) -> io::Result<Vec<String>> {
        let _listing = self.listing.lock();
        let mut names = Vec::new();
        let mut restart = true;
        let mut buffer = vec![0u64; 8192];
        loop {
            let mut status = IO_STATUS_BLOCK::default();
            let result = unsafe {
                nt::NtQueryDirectoryFile(
                    self.file.as_raw_handle(),
                    null_mut(),
                    None,
                    null(),
                    &mut status,
                    buffer.as_mut_ptr().cast(),
                    size_of_val(buffer.as_slice()) as u32,
                    nt::FileNamesInformation,
                    false,
                    null(),
                    restart,
                )
            };
            if result == win::STATUS_NO_MORE_FILES || result == win::STATUS_NO_SUCH_FILE {
                return Ok(names);
            }
            nt_status(result)?;
            let bytes = unsafe {
                std::slice::from_raw_parts(
                    buffer.as_ptr().cast::<u8>(),
                    size_of_val(buffer.as_slice()),
                )
            };
            let Some(data) = bytes.get(..status.Information) else {
                return Err(io::ErrorKind::InvalidData.into());
            };
            read_names(data, strict, &mut names)?;
            if names.len() >= limit {
                names.truncate(limit);
                return Ok(names);
            }
            restart = false;
        }
    }

    pub fn names(&self) -> io::Result<Vec<String>> {
        self.query_names(false, usize::MAX)
    }

    pub fn limited_names(&self, limit: usize) -> io::Result<Vec<String>> {
        self.query_names(true, limit)
    }

    pub fn all_names(&self) -> io::Result<Vec<String>> {
        self.query_names(true, usize::MAX)
    }

    pub fn move_entry(&self, from: &str, dest: &Folder, to: &str, replace: bool) -> io::Result<()> {
        let same_folder = std::ptr::eq(self, dest);
        let from = self.entry(from, fs::DELETE, nt::FILE_OPEN, 0)?;
        let to = name_utf16(to)?;
        rename_entry(
            &from,
            if same_folder { None } else { Some(dest) },
            &to,
            replace,
        )
    }

    pub fn rename(&self, from: &str, to: &str) -> io::Result<()> {
        self.move_entry(from, self, to, true)
    }

    fn remove_entry(&self, name: &str, kind: u32) -> io::Result<()> {
        let Some(file) = absent(self.entry(name, fs::DELETE, nt::FILE_OPEN, kind))? else {
            return Ok(());
        };
        dispose(file)
    }

    pub fn remove_folder_if(
        &self,
        name: &str,
        approve: impl FnOnce(&File) -> bool,
    ) -> io::Result<bool> {
        let Some(file) =
            absent(self.entry(name, fs::DELETE, nt::FILE_OPEN, nt::FILE_DIRECTORY_FILE))?
        else {
            return Ok(false);
        };
        if !approve(&file) {
            return Ok(false);
        }
        dispose(file)?;
        Ok(true)
    }

    pub fn remove(&self, name: &str) {
        let _ = self.delete_regular(name);
    }

    pub fn delete_regular(&self, name: &str) -> io::Result<()> {
        self.remove_entry(name, nt::FILE_NON_DIRECTORY_FILE)
    }

    pub fn delete_sealed(&self, name: &str) -> io::Result<()> {
        let file = self.entry(
            name,
            fs::DELETE | fs::FILE_WRITE_ATTRIBUTES,
            nt::FILE_OPEN,
            nt::FILE_NON_DIRECTORY_FILE,
        )?;
        crate::fs_modes::set_file_mode(&file, 0o600)?;
        dispose(file)
    }

    pub fn remove_folder(&self, name: &str) -> io::Result<()> {
        self.remove_entry(name, nt::FILE_DIRECTORY_FILE)
    }

    pub fn replace(&self, name: &str, bytes: &[u8]) -> io::Result<()> {
        self.write_atomic(name, bytes, true)
    }

    pub fn write_atomic(&self, name: &str, bytes: &[u8], replace: bool) -> io::Result<()> {
        if self.metadata_at(name)?.is_some_and(|meta| !meta.is_file()) {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let staged = format!("{STAGED_WRITE_PREFIX}{}", uuid::Uuid::new_v4().simple());
        let mut file = self.entry(
            &staged,
            fs::FILE_GENERIC_WRITE | fs::DELETE,
            nt::FILE_CREATE,
            nt::FILE_NON_DIRECTORY_FILE,
        )?;
        let result = file
            .write_all(bytes)
            .and_then(|()| file.sync_all())
            .and_then(|()| rename_entry(&file, None, &name_utf16(name)?, replace));
        if result.is_err() {
            let _ = dispose(file);
        }
        result
    }
}

fn dispose(file: File) -> io::Result<()> {
    let disposition = fs::FILE_DISPOSITION_INFO { DeleteFile: true };
    if unsafe {
        fs::SetFileInformationByHandle(
            file.as_raw_handle(),
            fs::FileDispositionInfo,
            (&raw const disposition).cast(),
            size_of_val(&disposition) as u32,
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

const RENAME_ATTEMPTS: u32 = 20;
const RENAME_PAUSE: std::time::Duration = std::time::Duration::from_millis(5);
const RENAME_REPLACE_IF_EXISTS: u32 = 0x1;
const RENAME_POSIX_SEMANTICS: u32 = 0x2;

fn rename_entry(
    file: &File,
    folder: Option<&Folder>,
    name: &[u16],
    replace: bool,
) -> io::Result<()> {
    let mut attempt = 1;
    loop {
        let status = if replace {
            match set_rename(
                file,
                folder,
                name,
                RENAME_REPLACE_IF_EXISTS | RENAME_POSIX_SEMANTICS,
                nt::FileRenameInformationEx,
            ) {
                win::STATUS_INVALID_INFO_CLASS
                | win::STATUS_NOT_SUPPORTED
                | win::STATUS_INVALID_PARAMETER => {
                    set_rename(file, folder, name, 1, nt::FileRenameInformation)
                }
                status => status,
            }
        } else {
            set_rename(file, folder, name, 0, nt::FileRenameInformation)
        };
        if attempt < RENAME_ATTEMPTS && rename_may_clear(status) {
            attempt += 1;
            std::thread::sleep(RENAME_PAUSE);
            continue;
        }
        return nt_status(status);
    }
}

fn rename_may_clear(status: win::NTSTATUS) -> bool {
    matches!(
        status,
        win::STATUS_SHARING_VIOLATION | win::STATUS_ACCESS_DENIED
    )
}

fn set_rename(
    file: &File,
    folder: Option<&Folder>,
    name: &[u16],
    flags: u32,
    class: nt::FILE_INFORMATION_CLASS,
) -> win::NTSTATUS {
    let header = std::mem::offset_of!(nt::FILE_RENAME_INFORMATION, FileName);
    let length = name.len() * 2;
    let bytes = (header + length).max(size_of::<nt::FILE_RENAME_INFORMATION>());
    let mut buffer = vec![0u64; bytes.div_ceil(8)];
    let base = buffer.as_mut_ptr().cast::<u8>();
    let info = base.cast::<nt::FILE_RENAME_INFORMATION>();
    unsafe {
        std::ptr::addr_of_mut!((*info).Anonymous)
            .cast::<u32>()
            .write(flags);
        std::ptr::addr_of_mut!((*info).RootDirectory)
            .write(folder.map_or(null_mut(), |folder| folder.file.as_raw_handle()));
        std::ptr::addr_of_mut!((*info).FileNameLength).write(length as u32);
        std::ptr::copy_nonoverlapping(name.as_ptr().cast::<u8>(), base.add(header), length);
    }
    let mut status = IO_STATUS_BLOCK::default();
    unsafe {
        nt::NtSetInformationFile(
            file.as_raw_handle(),
            &mut status,
            buffer.as_ptr().cast(),
            bytes as u32,
            class,
        )
    }
}

fn read_names(mut data: &[u8], strict: bool, names: &mut Vec<String>) -> io::Result<()> {
    loop {
        let invalid = || io::Error::from(io::ErrorKind::InvalidData);
        let word = |offset| -> io::Result<usize> {
            let bytes = data.get(offset..offset + 4).ok_or_else(invalid)?;
            Ok(u32::from_ne_bytes(bytes.try_into().map_err(|_| invalid())?) as usize)
        };
        let next = word(0)?;
        let length = word(8)?;
        if !length.is_multiple_of(2) || length > MAX_NAME * 2 {
            return Err(invalid());
        }
        let bytes = data.get(12..12 + length).ok_or_else(invalid)?;
        let parts: Vec<_> = bytes
            .as_chunks::<2>()
            .0
            .iter()
            .map(|pair| u16::from_ne_bytes(*pair))
            .collect();
        match String::from_utf16(&parts) {
            Ok(name) if name != "." && name != ".." => names.push(name),
            Err(_) if strict => return Err(invalid()),
            _ => {}
        }
        if next == 0 {
            return Ok(());
        }
        if next < 12 + length {
            return Err(invalid());
        }
        data = data.get(next..).ok_or_else(invalid)?;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::windows::ffi::OsStrExt;

    #[test]
    fn a_pointer_is_replaced_while_another_handle_still_reads_it() {
        let dir = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(dir.path()).unwrap();
        let folder = Folder::open(&root).unwrap();
        folder.replace("current", b"1.0.0-a").unwrap();
        let mut reader = OpenOptions::new()
            .read(true)
            .share_mode(SHARING)
            .open(root.join("current"))
            .unwrap();
        folder.replace("current", b"1.1.0-b").unwrap();
        assert_eq!(
            folder.read_bounded("current", 64).unwrap().as_deref(),
            Some(&b"1.1.0-b"[..])
        );
        let mut held = String::new();
        reader.read_to_string(&mut held).unwrap();
        assert_eq!(held, "1.0.0-a");
    }

    #[test]
    fn only_a_rename_that_may_clear_up_is_retried() {
        assert!(rename_may_clear(win::STATUS_SHARING_VIOLATION));
        assert!(rename_may_clear(win::STATUS_ACCESS_DENIED));
        assert!(!rename_may_clear(win::STATUS_OBJECT_NAME_COLLISION));
    }

    #[test]
    fn a_folder_others_may_write_is_seen_and_a_private_one_is_not() {
        let dir = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(dir.path()).unwrap();
        let private = root.join("private");
        std::fs::create_dir(&private).unwrap();
        let file = open_for_security(&private).unwrap();
        assert!(ours(&file));
        assert!(!others_may_change(&file, FOLDER_CHANGES, true));
        let shared = root.join("shared");
        std::fs::create_dir(&shared).unwrap();
        let granted = std::process::Command::new("icacls")
            .arg(&shared)
            .args(["/grant", "*S-1-1-0:(M)"])
            .output()
            .unwrap();
        assert!(granted.status.success());
        let file = open_for_security(&shared).unwrap();
        assert!(others_may_change(&file, FOLDER_CHANGES, true));
        assert!(others_may_change(&file, ANCESTOR_CHANGES, false));
        let handed_down = root.join("handed-down");
        std::fs::create_dir(&handed_down).unwrap();
        let granted = std::process::Command::new("icacls")
            .arg(&handed_down)
            .args(["/grant", "*S-1-1-0:(OI)(CI)(IO)(M)"])
            .output()
            .unwrap();
        assert!(granted.status.success());
        let file = open_for_security(&handed_down).unwrap();
        assert!(
            others_may_change(&file, FOLDER_CHANGES, true),
            "a grant only the folder's new files inherit still lets others write its launchers"
        );
        assert!(!others_may_change(&file, ANCESTOR_CHANGES, false));
    }

    fn everyone_ace(kind: u8, flags: u8, mask: u32, object: Option<u32>) -> Vec<u8> {
        let mut ace = vec![kind, flags, 0, 0];
        ace.extend_from_slice(&mask.to_le_bytes());
        if let Some(present) = object {
            ace.extend_from_slice(&present.to_le_bytes());
            let guids = (present & 0x1 != 0) as usize + (present & 0x2 != 0) as usize;
            ace.extend(std::iter::repeat_n(0xAB, 16 * guids));
        }
        ace.extend_from_slice(&[1, 1, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0]);
        let size = ace.len() as u16;
        ace[2..4].copy_from_slice(&size.to_le_bytes());
        ace
    }

    #[test]
    fn every_kind_of_allow_entry_is_read_for_who_it_lets_write() {
        let write = fs::FILE_ADD_FILE;
        let plain = everyone_ace(0x0, 0, write, None);
        assert_eq!(
            ace_grantee(&plain, FOLDER_CHANGES, true),
            Some(Grantee::At(8))
        );
        let conditional = everyone_ace(0x9, 0, write, None);
        assert_eq!(
            ace_grantee(&conditional, FOLDER_CHANGES, true),
            Some(Grantee::At(8))
        );
        let inherited_only = everyone_ace(0x0, 0x8 | 0x1, write, None);
        assert_eq!(
            ace_grantee(&inherited_only, FOLDER_CHANGES, true),
            Some(Grantee::At(8))
        );
        assert_eq!(ace_grantee(&inherited_only, FOLDER_CHANGES, false), None);
        let object = everyone_ace(0x5, 0, write, Some(0));
        assert_eq!(
            ace_grantee(&object, FOLDER_CHANGES, true),
            Some(Grantee::At(12))
        );
        let typed = everyone_ace(0xB, 0, write, Some(0x3));
        assert_eq!(
            ace_grantee(&typed, FOLDER_CHANGES, true),
            Some(Grantee::At(44))
        );
        assert_eq!(
            ace_grantee(&[0x4, 0, 8, 0, 2, 0, 0, 0], FOLDER_CHANGES, true),
            Some(Grantee::Anyone)
        );
        assert_eq!(
            ace_grantee(&[0x0, 0, 4, 0], FOLDER_CHANGES, true),
            Some(Grantee::Anyone)
        );
        let denied = everyone_ace(0x1, 0, write, None);
        assert_eq!(ace_grantee(&denied, FOLDER_CHANGES, true), None);
        let read_only = everyone_ace(0x0, 0, fs::FILE_LIST_DIRECTORY, None);
        assert_eq!(ace_grantee(&read_only, FOLDER_CHANGES, true), None);
    }

    #[test]
    fn a_folder_this_user_or_the_system_owns_is_trusted() {
        let dir = tempfile::tempdir().unwrap();
        let mine = open_for_security(&std::fs::canonicalize(dir.path()).unwrap()).unwrap();
        assert!(owned_by_us_or_the_system(&mine));
        let windows = std::env::var_os("SYSTEMROOT").unwrap();
        let system = open_for_security(Path::new(&windows)).unwrap();
        assert!(owned_by_us_or_the_system(&system));
    }

    #[test]
    fn a_failed_staged_write_is_removed_through_its_own_handle() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("existing"), b"kept").unwrap();
        let folder = Folder::open(dir.path()).unwrap();
        let error = folder
            .write_atomic("existing", b"replacement", false)
            .expect_err("renaming onto an existing file without replace fails");
        assert_eq!(error.kind(), io::ErrorKind::AlreadyExists);
        assert_eq!(std::fs::read(dir.path().join("existing")).unwrap(), b"kept");
        let leftovers: Vec<String> = folder
            .names()
            .unwrap()
            .into_iter()
            .filter(|name| is_staged_write(name))
            .collect();
        assert!(leftovers.is_empty(), "{leftovers:?}");
    }

    #[test]
    fn only_the_exact_staged_write_names_count_as_leftovers() {
        let staged = format!("{STAGED_WRITE_PREFIX}{}", uuid::Uuid::new_v4().simple());
        assert!(is_staged_write(&staged));
        assert!(!is_staged_write(".replace-"));
        assert!(!is_staged_write(
            ".replace-0123456789abcdef0123456789ABCDEF"
        ));
        assert!(!is_staged_write(
            ".replace-0123456789abcdef0123456789abcdef.nns"
        ));
        assert!(!is_staged_write("0123456789abcdef0123456789abcdef"));
    }

    #[test]
    fn folders_this_process_creates_count_as_ours_even_when_elevated() {
        let dir = tempfile::tempdir().unwrap();
        let made = dir.path().join("made-here");
        std::fs::create_dir(&made).unwrap();
        let file = OpenOptions::new()
            .access_mode(READ_DIRECTORY | fs::READ_CONTROL)
            .share_mode(SHARING)
            .custom_flags(fs::FILE_FLAG_BACKUP_SEMANTICS)
            .open(&made)
            .unwrap();
        assert!(ours(&file));
        assert!(!owned_by_any(&file, &[]));
        let everyone = vec![1u8, 1, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0];
        assert!(!owned_by_any(&file, &[everyone]));
        Folder::open(&made).unwrap();
    }

    const PLACEHOLDER_BYTES: &[u8] = b"bytes the cloud provider hands over on first read";

    unsafe extern "system" fn hand_over_placeholder_bytes(
        info: *const windows_sys::Win32::Storage::CloudFilters::CF_CALLBACK_INFO,
        parameters: *const windows_sys::Win32::Storage::CloudFilters::CF_CALLBACK_PARAMETERS,
    ) {
        use windows_sys::Win32::Storage::CloudFilters as cf;
        let info = unsafe { &*info };
        let wanted = unsafe { (*parameters).Anonymous.FetchData };
        let start = usize::try_from(wanted.RequiredFileOffset)
            .unwrap_or(0)
            .min(PLACEHOLDER_BYTES.len());
        let operation = cf::CF_OPERATION_INFO {
            StructSize: size_of::<cf::CF_OPERATION_INFO>() as u32,
            Type: cf::CF_OPERATION_TYPE_TRANSFER_DATA,
            ConnectionKey: info.ConnectionKey,
            TransferKey: info.TransferKey,
            CorrelationVector: info.CorrelationVector,
            SyncStatus: null(),
            RequestKey: info.RequestKey,
        };
        let mut transfer = cf::CF_OPERATION_PARAMETERS {
            ParamSize: (std::mem::offset_of!(cf::CF_OPERATION_PARAMETERS, Anonymous)
                + size_of::<cf::CF_OPERATION_PARAMETERS_0_0>()) as u32,
            Anonymous: cf::CF_OPERATION_PARAMETERS_0 {
                TransferData: cf::CF_OPERATION_PARAMETERS_0_0 {
                    Flags: cf::CF_OPERATION_TRANSFER_DATA_FLAG_NONE,
                    CompletionStatus: 0,
                    Buffer: PLACEHOLDER_BYTES[start..].as_ptr().cast(),
                    Offset: start as i64,
                    Length: (PLACEHOLDER_BYTES.len() - start) as i64,
                },
            },
        };
        unsafe { cf::CfExecute(&operation, &mut transfer) };
    }

    #[test]
    fn cloud_operations_reject_missing_or_invalid_paths() {
        let root = tempfile::tempdir().unwrap();
        for path in [root.path().join("missing"), root.path().join("bad\0name")] {
            assert!(!is_cloud_placeholder(&path));
            assert!(!hydrate_cloud_placeholder(&path));
        }
    }

    #[test]
    fn a_dehydrated_cloud_placeholder_reads_its_bytes_through_read_bounded() {
        use windows_sys::Win32::Storage::CloudFilters as cf;
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("sync-root");
        std::fs::create_dir(&root).unwrap();
        let root_wide: Vec<u16> = root
            .as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        let name: Vec<u16> = "Ardia test provider"
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        let version: Vec<u16> = "1".encode_utf16().chain(std::iter::once(0)).collect();
        let identity = b"ardia-sync-root";
        let registration = cf::CF_SYNC_REGISTRATION {
            StructSize: size_of::<cf::CF_SYNC_REGISTRATION>() as u32,
            ProviderName: name.as_ptr(),
            ProviderVersion: version.as_ptr(),
            SyncRootIdentity: identity.as_ptr().cast(),
            SyncRootIdentityLength: identity.len() as u32,
            FileIdentity: null(),
            FileIdentityLength: 0,
            ProviderId: windows_sys::core::GUID::from_u128(0x6c1f7a3e_52b4_4c8e_9d2a_a7d1a0c10d01),
        };
        let policies = cf::CF_SYNC_POLICIES {
            StructSize: size_of::<cf::CF_SYNC_POLICIES>() as u32,
            Hydration: cf::CF_HYDRATION_POLICY {
                Primary: cf::CF_HYDRATION_POLICY_FULL,
                Modifier: 0,
            },
            Population: cf::CF_POPULATION_POLICY {
                Primary: cf::CF_POPULATION_POLICY_ALWAYS_FULL,
                Modifier: 0,
            },
            InSync: cf::CF_INSYNC_POLICY_NONE,
            HardLink: cf::CF_HARDLINK_POLICY_NONE,
            PlaceholderManagement: cf::CF_PLACEHOLDER_MANAGEMENT_POLICY_DEFAULT,
        };
        let registered = unsafe {
            cf::CfRegisterSyncRoot(
                root_wide.as_ptr(),
                &registration,
                &policies,
                cf::CF_REGISTER_FLAG_NONE,
            )
        };
        assert!(
            registered >= 0,
            "CfRegisterSyncRoot failed with {registered:#x}"
        );
        let callbacks = [
            cf::CF_CALLBACK_REGISTRATION {
                Type: cf::CF_CALLBACK_TYPE_FETCH_DATA,
                Callback: Some(hand_over_placeholder_bytes),
            },
            cf::CF_CALLBACK_REGISTRATION {
                Type: cf::CF_CALLBACK_TYPE_NONE,
                Callback: None,
            },
        ];
        let mut key: cf::CF_CONNECTION_KEY = 0;
        let connected = unsafe {
            cf::CfConnectSyncRoot(
                root_wide.as_ptr(),
                callbacks.as_ptr(),
                null(),
                cf::CF_CONNECT_FLAG_NONE,
                &mut key,
            )
        };
        assert!(
            connected >= 0,
            "CfConnectSyncRoot failed with {connected:#x}"
        );
        let file_name: Vec<u16> = "notes.txt"
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        let file_identity = b"notes";
        let mut placeholder = cf::CF_PLACEHOLDER_CREATE_INFO {
            RelativeFileName: file_name.as_ptr(),
            FsMetadata: cf::CF_FS_METADATA {
                BasicInfo: fs::FILE_BASIC_INFO {
                    FileAttributes: fs::FILE_ATTRIBUTE_NORMAL,
                    ..Default::default()
                },
                FileSize: PLACEHOLDER_BYTES.len() as i64,
            },
            FileIdentity: file_identity.as_ptr().cast(),
            FileIdentityLength: file_identity.len() as u32,
            Flags: cf::CF_PLACEHOLDER_CREATE_FLAG_MARK_IN_SYNC,
            Result: 0,
            CreateUsn: 0,
        };
        let mut processed = 0u32;
        let created = unsafe {
            cf::CfCreatePlaceholders(
                root_wide.as_ptr(),
                &mut placeholder,
                1,
                cf::CF_CREATE_FLAG_NONE,
                &mut processed,
            )
        };
        let read = Folder::open(&root).and_then(|folder| {
            let tagged = folder
                .open_entry(
                    "notes.txt",
                    fs::FILE_GENERIC_READ,
                    nt::FILE_OPEN,
                    nt::FILE_NON_DIRECTORY_FILE,
                )
                .and_then(|file| reparse_tag(&file))?;
            Ok((tagged, folder.read_bounded("notes.txt", 4096)?))
        });
        unsafe { cf::CfDisconnectSyncRoot(key) };
        unsafe { cf::CfUnregisterSyncRoot(root_wide.as_ptr()) };
        assert!(
            created >= 0 && processed == 1,
            "CfCreatePlaceholders failed with {created:#x}"
        );
        let (tag, bytes) = read.unwrap();
        assert!(tag.is_some_and(is_cloud_placeholder_tag), "{tag:?}");
        assert_eq!(bytes.as_deref(), Some(PLACEHOLDER_BYTES));
    }

    #[test]
    fn cloud_placeholders_pass_and_every_redirecting_reparse_tag_is_refused() {
        for cloud in [0x9000_001A, 0x9000_101A, 0x9000_201A, 0x9000_F01A] {
            assert!(is_cloud_placeholder_tag(cloud), "{cloud:#x}");
        }
        for other in [
            0xA000_000C,
            0xA000_0003,
            0x8000_001B,
            0x8000_0018,
            0x8000_0013,
            0x8000_0017,
            0xA000_001D,
            0x9000_001C,
            0x9000_001B,
        ] {
            assert!(!is_cloud_placeholder_tag(other), "{other:#x}");
        }
    }

    #[test]
    fn desktop_folder_handles_refuse_non_relative_names_at_the_sink() {
        let root = tempfile::tempdir().unwrap();
        let folder = Folder::open(root.path()).unwrap();
        folder.replace("entry", b"safe").unwrap();
        for name in [
            "",
            ".",
            "..",
            "../entry",
            r"..\entry",
            r"C:\entry",
            r"\?\C:\entry",
            "entry:hidden",
            "entry.",
            "entry ",
            "entry\0",
            "entry\n",
        ] {
            assert_eq!(
                folder.replace(name, b"bad").unwrap_err().kind(),
                io::ErrorKind::InvalidInput,
                "{name:?}"
            );
        }
        assert_eq!(
            folder.read_bounded("entry", 4).unwrap().as_deref(),
            Some(b"safe".as_slice())
        );
        assert!(folder.read_bounded("entry", 3).is_err());
        assert!(folder.read_bounded("absent", 10).unwrap().is_none());
    }

    #[test]
    fn desktop_folder_handles_open_list_replace_and_move_relative_entries() {
        let root = tempfile::tempdir().unwrap();
        let folder = Folder::open(root.path()).unwrap();
        let inner = folder.create_folder_new("inside").unwrap();
        inner.replace("file", b"one").unwrap();
        inner.replace("file", b"two").unwrap();
        assert_eq!(folder.names().unwrap(), ["inside"]);
        assert_eq!(folder.names().unwrap(), ["inside"]);
        assert_eq!(
            folder
                .read_path_bounded("inside/file", 10)
                .unwrap()
                .as_deref(),
            Some(b"two".as_slice())
        );
        assert!(inner.write_atomic("file", b"lose", false).is_err());
        inner.move_entry("file", &folder, "moved", false).unwrap();
        assert!(inner.read_bounded("file", 10).unwrap().is_none());
        assert_eq!(
            folder.read_bounded("moved", 10).unwrap().as_deref(),
            Some(b"two".as_slice())
        );
        folder.delete_regular("moved").unwrap();
        drop(inner);
        folder.remove_folder("inside").unwrap();
        assert!(folder.names().unwrap().is_empty());
    }

    #[test]
    fn desktop_folder_handles_reject_reparse_points() {
        let root = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        std::fs::write(outside.path().join("file"), "outside").unwrap();
        let link = root.path().join("redirect");
        if let Err(problem) = std::os::windows::fs::symlink_dir(outside.path(), &link) {
            assert_eq!(problem.raw_os_error(), Some(1314));
            return;
        }
        let folder = Folder::open(root.path()).unwrap();
        assert!(folder.folder_at("redirect").is_err());
        assert!(folder.read_path_bounded("redirect/file", 100).is_err());
        assert!(folder.remove_folder("redirect").is_err());
        assert_eq!(
            std::fs::read_to_string(outside.path().join("file")).unwrap(),
            "outside"
        );
    }
}
