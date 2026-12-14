use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use ardia_engine::{EngineTabId, ExtensionActionStates, ExtensionViewKind, Services, TabCommand};
use ardia_state::extension_rules::ExtensionInstallSource;
use ardia_state::{ProfileId, TabId, WindowId};
use ardia_ui::host_data::{ExtensionItem, ExtensionList, ExtensionPopupView, HostTopics};
use ardia_ui::primitives::favicon::decode_data_uri;
use serde_json::{Value, json};

use crate::coordinator::AppCoordinator;

mod changes;

#[derive(Default)]
pub(crate) struct ActionRefresh {
    state: ActionRefreshState,
    generation: u64,
}

#[derive(Default)]
enum ActionRefreshState {
    #[default]
    Never,
    Idle {
        last_at: std::time::Instant,
    },
    Scheduled {
        last_at: std::time::Instant,
        generation: u64,
    },
}

pub(crate) enum ActionRefreshPlan {
    Immediate,
    Coalesced,
    Schedule {
        wait: std::time::Duration,
        generation: u64,
    },
}

impl ActionRefresh {
    pub(crate) fn mark_refreshed(&mut self, now: std::time::Instant) {
        self.generation = self.generation.wrapping_add(1);
        self.state = ActionRefreshState::Idle { last_at: now };
    }

    pub(crate) fn request(
        &mut self,
        now: std::time::Instant,
        coalesce: std::time::Duration,
    ) -> ActionRefreshPlan {
        match self.state {
            ActionRefreshState::Scheduled { last_at, .. }
                if now.saturating_duration_since(last_at) < coalesce =>
            {
                ActionRefreshPlan::Coalesced
            }
            ActionRefreshState::Idle { last_at }
                if now.saturating_duration_since(last_at) < coalesce =>
            {
                let elapsed = now.saturating_duration_since(last_at);
                self.generation = self.generation.wrapping_add(1);
                let generation = self.generation;
                self.state = ActionRefreshState::Scheduled {
                    last_at,
                    generation,
                };
                ActionRefreshPlan::Schedule {
                    wait: coalesce.saturating_sub(elapsed),
                    generation,
                }
            }
            ActionRefreshState::Never
            | ActionRefreshState::Idle { .. }
            | ActionRefreshState::Scheduled { .. } => {
                self.mark_refreshed(now);
                ActionRefreshPlan::Immediate
            }
        }
    }

    pub(crate) fn take_scheduled(&mut self, generation: u64, now: std::time::Instant) -> bool {
        if matches!(
            self.state,
            ActionRefreshState::Scheduled {
                generation: pending,
                ..
            } if pending == generation
        ) {
            self.state = ActionRefreshState::Idle { last_at: now };
            true
        } else {
            false
        }
    }

    #[cfg(test)]
    pub(crate) fn scheduled_generation(&self) -> Option<u64> {
        match self.state {
            ActionRefreshState::Scheduled { generation, .. } => Some(generation),
            ActionRefreshState::Never | ActionRefreshState::Idle { .. } => None,
        }
    }
}

pub(crate) type ExtensionInstallNotices = std::collections::HashMap<
    String,
    std::collections::VecDeque<crate::counted::Counted<ExtensionInstallNotice>>,
>;

pub(crate) struct ExtensionInstallNotice {
    id: String,
    name: String,
    lookup: Option<Arc<()>>,
}

fn install_notice_identity(service: &ardia_engine::ServiceEvent) -> Option<(&str, &str)> {
    let folder = std::path::Path::new(service.profile.as_deref()?)
        .file_name()?
        .to_str()?;
    let id = service.payload.get("id")?.as_str()?;
    (!service.off_the_record && crate::import_readers::extensions::is_extension_id(id))
        .then_some((folder, id))
}

fn install_notice_window(
    state: &ardia_state::BrowserState,
    folder: &str,
) -> Option<(WindowId, ProfileId)> {
    state.focus_order.iter().find_map(|id| {
        let window = state.window(id.as_str())?;
        (window.kind.has_tabs()
            && !window.profile_id.is_incognito()
            && crate::reconcile::canonical_profile_folder(state, &window.profile_id) == folder)
            .then(|| (id.clone(), window.profile_id.clone()))
    })
}

pub const MAX_DROPPED_CRX: u64 = 1 << 30;
const MAX_CRX_INSTALLS: usize = 4;
const INSTALL_NOTICE_RETRY_DELAY: std::time::Duration = std::time::Duration::from_millis(200);
pub const DROPPED_CRX_FOLDER: &str = "DroppedExtensions";
const STAGED_CRX_NAME: &str = "extension.crx";
const STAGING_PREFIX: &str = "ardia-crx-";
const STAGING_MARKER: &str = ".ardia-staged-crx";

#[cfg(all(test, unix))]
thread_local! {
    static AFTER_STAGING_LISTED: std::cell::RefCell<Option<Box<dyn Fn()>>> =
        std::cell::RefCell::new(None);
}

#[cfg(any(unix, windows))]
static STAGED_THIS_RUN: parking_lot::Mutex<std::collections::BTreeSet<String>> =
    parking_lot::Mutex::new(std::collections::BTreeSet::new());

struct CrxInstallSlot(Arc<AtomicUsize>);

impl CrxInstallSlot {
    fn reserve(active: Arc<AtomicUsize>) -> Option<Self> {
        active
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |count| {
                (count < MAX_CRX_INSTALLS).then_some(count + 1)
            })
            .ok()?;
        Some(Self(active))
    }
}

impl Drop for CrxInstallSlot {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::Relaxed);
    }
}

pub struct StagedCrx {
    pub folder: std::path::PathBuf,
    pub file: std::path::PathBuf,
    #[cfg(unix)]
    root: std::os::fd::OwnedFd,
    #[cfg(windows)]
    root: crate::plugins::beneath::Folder,
    #[cfg(windows)]
    holding: Option<crate::plugins::beneath::Folder>,
    #[cfg(windows)]
    identity: (u64, u128),
    name: String,
}

#[cfg(unix)]
impl Drop for StagedCrx {
    fn drop(&mut self) {
        use std::os::fd::AsFd;
        if let Ok(name) = std::ffi::CString::new(self.name.as_str()) {
            match remove_staged_folder(self.root.as_fd(), &name) {
                Ok(true) => {}
                Ok(false) => log::warn!("a staged extension's folder changed, so it was left"),
                Err(problem) => log::warn!("a staged extension wasn't removed: {problem}"),
            }
        }
        STAGED_THIS_RUN.lock().remove(&self.name);
    }
}

#[cfg(any(unix, windows))]
fn refused(why: &str) -> std::io::Error {
    std::io::Error::new(std::io::ErrorKind::InvalidInput, why.to_owned())
}

#[cfg(unix)]
fn owned_fd(fd: libc::c_int) -> std::io::Result<std::os::fd::OwnedFd> {
    use std::os::fd::FromRawFd;
    if fd < 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(unsafe { std::os::fd::OwnedFd::from_raw_fd(fd) })
}

#[cfg(unix)]
fn open_dir_at(
    parent: std::os::fd::BorrowedFd<'_>,
    name: &std::ffi::CStr,
) -> std::io::Result<std::os::fd::OwnedFd> {
    use std::os::fd::AsRawFd;
    owned_fd(unsafe {
        libc::openat(
            parent.as_raw_fd(),
            name.as_ptr(),
            libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC,
        )
    })
}

#[cfg(unix)]
fn private_staging_folder(owner: u32, mode: u32, me: u32) -> std::io::Result<()> {
    if owner != me {
        return Err(refused("the staging folder belongs to someone else"));
    }
    if mode & 0o077 != 0 {
        return Err(refused("the staging folder is open to other users"));
    }
    Ok(())
}

#[cfg(unix)]
fn open_staging_root(
    root: &std::path::Path,
    create: bool,
) -> std::io::Result<Option<std::os::fd::OwnedFd>> {
    use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt};
    if create {
        if let Some(parent) = root.parent() {
            std::fs::create_dir_all(parent)?;
        }
        match std::fs::DirBuilder::new().mode(0o700).create(root) {
            Err(problem) if problem.kind() != std::io::ErrorKind::AlreadyExists => {
                return Err(problem);
            }
            _ => {}
        }
    }
    let dir = match std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC)
        .open(root)
    {
        Ok(dir) => dir,
        Err(problem) if !create && problem.kind() == std::io::ErrorKind::NotFound => {
            return Ok(None);
        }
        Err(problem) if problem.raw_os_error() == Some(libc::ELOOP) => {
            return Err(refused("the staging folder is a link"));
        }
        Err(problem) => return Err(problem),
    };
    let meta = dir.metadata()?;
    if !meta.is_dir() {
        return Err(refused("the staging folder isn't a folder"));
    }
    private_staging_folder(meta.uid(), meta.mode(), unsafe { libc::geteuid() })?;
    Ok(Some(dir.into()))
}

#[cfg(unix)]
fn entries_of(dir: std::os::fd::BorrowedFd<'_>) -> std::io::Result<Vec<std::ffi::CString>> {
    use std::os::fd::{AsRawFd, IntoRawFd};
    let copy = owned_fd(unsafe { libc::fcntl(dir.as_raw_fd(), libc::F_DUPFD_CLOEXEC, 0) })?;
    let stream = unsafe { libc::fdopendir(copy.as_raw_fd()) };
    if stream.is_null() {
        return Err(std::io::Error::last_os_error());
    }
    let _ = copy.into_raw_fd();
    unsafe { libc::rewinddir(stream) };
    let mut names = Vec::new();
    loop {
        crate::posix::clear_errno();
        let entry = unsafe { libc::readdir(stream) };
        if entry.is_null() {
            let problem = std::io::Error::last_os_error();
            if problem.raw_os_error().is_some_and(|code| code != 0) {
                unsafe { libc::closedir(stream) };
                return Err(problem);
            }
            break;
        }
        let name = unsafe { std::ffi::CStr::from_ptr((*entry).d_name.as_ptr()) };
        if name.to_bytes() != b"." && name.to_bytes() != b".." {
            names.push(name.to_owned());
        }
    }
    unsafe { libc::closedir(stream) };
    Ok(names)
}

#[cfg(any(unix, windows))]
fn is_staging_name(name: &[u8]) -> bool {
    name.strip_prefix(STAGING_PREFIX.as_bytes())
        .is_some_and(|id| id.len() == 32 && id.iter().all(u8::is_ascii_hexdigit))
}

#[cfg(unix)]
fn entry_info(
    dir: std::os::fd::BorrowedFd<'_>,
    name: &std::ffi::CStr,
) -> std::io::Result<libc::stat> {
    use std::os::fd::AsRawFd;
    let mut info: libc::stat = unsafe { std::mem::zeroed() };
    if unsafe {
        libc::fstatat(
            dir.as_raw_fd(),
            name.as_ptr(),
            &mut info,
            libc::AT_SYMLINK_NOFOLLOW,
        )
    } != 0
    {
        return Err(std::io::Error::last_os_error());
    }
    Ok(info)
}

#[cfg(unix)]
fn remove_staged_folder(
    root: std::os::fd::BorrowedFd<'_>,
    name: &std::ffi::CStr,
) -> std::io::Result<bool> {
    use std::os::fd::{AsFd, AsRawFd};
    if !is_staging_name(name.to_bytes()) {
        return Ok(false);
    }
    let dir = match open_dir_at(root, name) {
        Ok(dir) => dir,
        Err(problem)
            if matches!(
                problem.raw_os_error(),
                Some(libc::ENOENT | libc::ELOOP | libc::ENOTDIR)
            ) =>
        {
            return Ok(false);
        }
        Err(problem) => return Err(problem),
    };
    let me = unsafe { libc::geteuid() };
    let mut info: libc::stat = unsafe { std::mem::zeroed() };
    if unsafe { libc::fstat(dir.as_raw_fd(), &mut info) } != 0 {
        return Err(std::io::Error::last_os_error());
    }
    if info.st_uid != me {
        return Ok(false);
    }
    let marker = std::ffi::CString::new(STAGING_MARKER).map_err(|_| refused("bad name"))?;
    let staged = std::ffi::CString::new(STAGED_CRX_NAME).map_err(|_| refused("bad name"))?;
    let entries = entries_of(dir.as_fd())?;
    if !entries.contains(&marker) || entries.iter().any(|e| *e != marker && *e != staged) {
        return Ok(false);
    }
    let ours = |name: &std::ffi::CStr| {
        entry_info(dir.as_fd(), name)
            .map(|info| info.st_mode & libc::S_IFMT == libc::S_IFREG && info.st_uid == me)
    };
    if !ours(&marker)? || (entries.contains(&staged) && !ours(&staged)?) {
        return Ok(false);
    }
    #[cfg(test)]
    AFTER_STAGING_LISTED.with(|hook| {
        if let Some(hook) = hook.borrow().as_ref() {
            hook();
        }
    });
    for file in [&staged, &marker] {
        if !entries.contains(file) {
            continue;
        }
        if !ours(file)? {
            return Ok(false);
        }
        if unsafe { libc::unlinkat(dir.as_raw_fd(), file.as_ptr(), 0) } != 0 {
            let problem = std::io::Error::last_os_error();
            if problem.raw_os_error() != Some(libc::ENOENT) {
                return Err(problem);
            }
        }
    }
    drop(dir);
    if unsafe { libc::unlinkat(root.as_raw_fd(), name.as_ptr(), libc::AT_REMOVEDIR) } != 0 {
        let problem = std::io::Error::last_os_error();
        return match problem.raw_os_error() {
            Some(libc::ENOENT) => Ok(true),
            Some(libc::ENOTEMPTY | libc::EEXIST) => Ok(false),
            _ => Err(problem),
        };
    }
    Ok(true)
}

#[cfg(unix)]
pub fn stage_dropped_crx(
    path: &std::path::Path,
    root: &std::path::Path,
    limit: u64,
) -> std::io::Result<StagedCrx> {
    use std::io::Read;
    use std::os::fd::{AsFd, AsRawFd};
    use std::os::unix::fs::OpenOptionsExt;
    if !path.is_absolute()
        || !path
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("crx"))
    {
        return Err(refused("not an absolute path to a .crx file"));
    }
    let source = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK | libc::O_CLOEXEC)
        .open(path)?;
    let meta = source.metadata()?;
    if !meta.is_file() {
        return Err(refused("not a regular file"));
    }
    if meta.len() > limit {
        return Err(refused("over the size limit"));
    }
    let Some(root_fd) = open_staging_root(root, true)? else {
        return Err(refused("the staging folder is missing"));
    };
    let name = format!("{STAGING_PREFIX}{}", uuid::Uuid::new_v4().simple());
    let folder_name = std::ffi::CString::new(name.as_str()).map_err(|_| refused("bad name"))?;
    let file_name = std::ffi::CString::new(STAGED_CRX_NAME).map_err(|_| refused("bad name"))?;
    STAGED_THIS_RUN.lock().insert(name.clone());
    if unsafe { libc::mkdirat(root_fd.as_raw_fd(), folder_name.as_ptr(), 0o700) } != 0 {
        let problem = std::io::Error::last_os_error();
        STAGED_THIS_RUN.lock().remove(&name);
        return Err(problem);
    }
    let folder = root.join(&name);
    let staged = StagedCrx {
        file: folder.join(STAGED_CRX_NAME),
        folder,
        root: root_fd,
        name,
    };
    let folder_fd = open_dir_at(staged.root.as_fd(), &folder_name)?;
    let marker = std::ffi::CString::new(STAGING_MARKER).map_err(|_| refused("bad name"))?;
    drop(owned_fd(unsafe {
        libc::openat(
            folder_fd.as_raw_fd(),
            marker.as_ptr(),
            libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL | libc::O_NOFOLLOW | libc::O_CLOEXEC,
            0o600 as libc::c_uint,
        )
    })?);
    let mut out = std::fs::File::from(owned_fd(unsafe {
        libc::openat(
            folder_fd.as_raw_fd(),
            file_name.as_ptr(),
            libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL | libc::O_NOFOLLOW | libc::O_CLOEXEC,
            0o600 as libc::c_uint,
        )
    })?);
    let copied = std::io::copy(&mut source.take(limit + 1), &mut out)?;
    if copied > limit {
        return Err(refused("over the size limit"));
    }
    out.sync_all()?;
    Ok(staged)
}

#[cfg(unix)]
pub fn reclaim_dropped_crx_staging(root: &std::path::Path) -> std::io::Result<usize> {
    use std::os::fd::AsFd;
    let Some(dir) = open_staging_root(root, false)? else {
        return Ok(0);
    };
    let mut reclaimed = 0;
    for name in entries_of(dir.as_fd())? {
        let staged_now = STAGED_THIS_RUN.lock();
        if name.to_str().is_ok_and(|name| staged_now.contains(name)) {
            continue;
        }
        match remove_staged_folder(dir.as_fd(), &name) {
            Ok(true) => reclaimed += 1,
            Ok(false) => {}
            Err(problem) => log::warn!("an abandoned staged extension wasn't removed: {problem}"),
        }
    }
    Ok(reclaimed)
}

#[cfg(windows)]
pub fn stage_dropped_crx(
    path: &std::path::Path,
    root: &std::path::Path,
    limit: u64,
) -> std::io::Result<StagedCrx> {
    use crate::opened_file::{Links, Opened, open};
    use crate::plugins::beneath::Folder;
    use std::io::Read;
    if !path.is_absolute()
        || !path
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("crx"))
    {
        return Err(refused("not an absolute path to a .crx file"));
    }
    let (source, meta) = match open(path, Links::Refuse) {
        Opened::File(file, meta) => (file, meta),
        Opened::Failed(error) => return Err(error),
        Opened::Missing => return Err(refused("not a regular file")),
    };
    if !meta.is_file() || meta.len() > limit {
        return Err(refused("not a regular file within the size limit"));
    }

    std::fs::create_dir_all(root)?;
    let root = Folder::open(root)?;
    let name = format!("{STAGING_PREFIX}{}", uuid::Uuid::new_v4().simple());
    let mut active = STAGED_THIS_RUN.lock();
    let held = root.create_folder_new(&name)?;
    let identity = held.identity()?;
    let folder = held.path()?;
    drop(held.create_regular(STAGING_MARKER)?);
    active.insert(name.clone());
    drop(active);
    let staged = StagedCrx {
        file: folder.join(STAGED_CRX_NAME),
        folder,
        root,
        holding: Some(held),
        identity,
        name,
    };
    let mut out = staged
        .holding
        .as_ref()
        .ok_or_else(|| refused("the staging folder is missing"))?
        .create_regular(STAGED_CRX_NAME)?;
    let copied = std::io::copy(&mut source.take(limit.saturating_add(1)), &mut out)?;
    if copied > limit {
        return Err(refused("over the size limit"));
    }
    out.sync_all()?;
    Ok(staged)
}

#[cfg(windows)]
fn reclaim_one(
    root: &crate::plugins::beneath::Folder,
    name: &str,
    expected: Option<(u64, u128)>,
) -> std::io::Result<bool> {
    use crate::plugins::beneath::file_identity;
    if !is_staging_name(name.as_bytes()) {
        return Ok(false);
    }
    let dir = root.folder_at(name)?;
    let id = dir.identity()?;
    let contents = dir.limited_names(3)?;
    if expected.is_some_and(|expected| expected != id)
        || !contents.iter().any(|entry| entry == STAGING_MARKER)
        || contents
            .iter()
            .any(|entry| entry != STAGING_MARKER && entry != STAGED_CRX_NAME)
        || contents
            .iter()
            .any(|name| !dir.regular_size(name).is_ok_and(|size| size.is_some()))
    {
        return Ok(false);
    }
    dir.delete_regular(STAGED_CRX_NAME)?;
    dir.delete_regular(STAGING_MARKER)?;
    drop(dir);
    root.remove_folder_if(name, |file| file_identity(file).ok() == Some(id))
}

#[cfg(windows)]
impl Drop for StagedCrx {
    fn drop(&mut self) {
        drop(self.holding.take());
        if let Err(problem) = reclaim_one(&self.root, &self.name, Some(self.identity)) {
            log::warn!("a staged extension wasn't removed: {problem}");
        }
        STAGED_THIS_RUN.lock().remove(&self.name);
    }
}

#[cfg(windows)]
pub fn reclaim_dropped_crx_staging(root: &std::path::Path) -> std::io::Result<usize> {
    use crate::plugins::beneath::Folder;
    let dir = match Folder::open(root) {
        Ok(dir) => dir,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(0),
        Err(error) => return Err(error),
    };
    let active = STAGED_THIS_RUN.lock();
    let mut reclaimed = 0;
    for name in dir.limited_names(4096)? {
        if !active.contains(&name) {
            match reclaim_one(&dir, &name, None) {
                Ok(true) => reclaimed += 1,
                Ok(false) => {}
                Err(problem) => {
                    log::warn!("an abandoned staged extension wasn't removed: {problem}")
                }
            }
        }
    }
    Ok(reclaimed)
}

pub const POPUP_SIZE: (f32, f32) = (25.0, 25.0);

#[derive(Clone, Debug, PartialEq)]
pub struct SidePanelCard {
    pub url: String,
    pub engine_tab: EngineTabId,
    pub owners: std::collections::HashSet<TabId>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct SidePanelEntry {
    pub extension_id: String,
    pub engine_tab: Option<EngineTabId>,
    pub tab: Option<TabId>,
    pub hidden: bool,
    pub shown_tabs: std::collections::HashSet<TabId>,
    pub closed_tabs: std::collections::HashSet<TabId>,
    pub cards: Vec<SidePanelCard>,
    pub synced_for: Option<TabId>,
    pub sync_queued: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PopupEntry {
    pub extension_id: String,
    pub name: String,
    pub engine_tab: EngineTabId,
    pub opened_on: TabId,
    pub size: (f32, f32),
    pub sized: bool,
}

fn text(value: &Value, key: &str) -> String {
    value
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned()
}

fn flag(value: &Value, key: &str) -> bool {
    value.get(key).and_then(Value::as_bool).unwrap_or(false)
}

fn image_of(url: &str) -> Option<Arc<gpui::Image>> {
    url.starts_with("data:")
        .then(|| decode_data_uri(url))
        .flatten()
}

pub fn parse_list(reply: &Value, private: bool) -> Vec<ExtensionItem> {
    let rows = reply
        .get("extensions")
        .or(Some(reply))
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    rows.iter()
        .filter_map(|row| {
            let id = text(row, "id");
            if id.is_empty() || (private && !flag(row, "incognito")) {
                return None;
            }
            let action_icon = text(row, "actionIcon");
            let icon = image_of(&action_icon).or_else(|| image_of(&text(row, "icon")));
            Some(ExtensionItem {
                name: Some(text(row, "name"))
                    .filter(|name| !name.is_empty())
                    .unwrap_or_else(|| id.clone()),
                id,
                icon,
                enabled: flag(row, "enabled"),
                pinned: flag(row, "pinned"),
                pinned_index: row
                    .get("pinnedIndex")
                    .and_then(Value::as_u64)
                    .and_then(|index| u32::try_from(index).ok()),
                has_action: row
                    .get("hasAction")
                    .and_then(Value::as_bool)
                    .unwrap_or(true),
                action_title: text(row, "actionTitle"),
                badge: String::new(),
                badge_color: None,
                badge_text_color: None,
                action_enabled: true,
                may_modify: flag(row, "mayModify"),
                options_url: Some(text(row, "optionsUrl")).filter(|url| !url.is_empty()),
                from_web_store: ExtensionInstallSource::from_engine_row(row)
                    == ExtensionInstallSource::WebStore,
                side_panel: !text(row, "sidePanel").is_empty(),
            })
        })
        .collect()
}

pub fn with_action_states(
    items: &[ExtensionItem],
    states: &ExtensionActionStates,
) -> Vec<ExtensionItem> {
    items
        .iter()
        .map(|item| {
            let mut item = item.clone();
            if let Some(state) = states.get(&item.id) {
                if !state.title.is_empty() {
                    item.action_title = state.title.clone();
                }
                item.badge = state.badge_text.chars().take(4).collect();
                item.badge_color = state.badge_color.clone();
                item.badge_text_color = state.badge_text_color.clone();
                item.action_enabled = state.enabled;
                if let Some(icon) = state.icon.as_deref().and_then(image_of) {
                    item.icon = Some(icon);
                }
            }
            item
        })
        .collect()
}

fn popup_url(states: &ExtensionActionStates, extension_id: &str) -> Option<String> {
    let popup = states.get(extension_id)?.popup.as_ref()?;
    let url = popup
        .as_str()
        .map(str::to_owned)
        .or_else(|| popup.get("url").and_then(Value::as_str).map(str::to_owned))?;
    url.starts_with("chrome-extension://").then_some(url)
}

pub(crate) struct ExtensionLoad {
    request: Arc<()>,
    stage: ExtensionLoadStage,
}

#[derive(Clone, Copy)]
enum ExtensionLoadStage {
    Listing { refresh: bool },
    ReadingManifests,
}

impl crate::coordinator::Bridge {
    fn clear_profile_action_states(
        &mut self,
        state: &ardia_state::BrowserState,
        profile: &ProfileId,
    ) {
        for (id, runtime) in &mut self.tab_runtime {
            if let Some(tab) = state.tab(id.as_str())
                && (tab.profile_id == *profile
                    || (tab.profile_id.is_incognito()
                        && tab.profile_id.incognito_original() == *profile))
            {
                runtime.action_states = None;
            }
        }
    }

    fn clear_action_states(&mut self) {
        for runtime in self.tab_runtime.values_mut() {
            runtime.action_states = None;
        }
    }

    fn discard_install_notice(&mut self, folder: &str, id: &str) {
        if let Some(notices) = self.extension_install_notices.get_mut(folder) {
            notices.retain(|notice| notice.get().id != id);
            if notices.is_empty() {
                self.extension_install_notices.remove(folder);
            }
        }
    }

    pub(crate) fn begin_extension_load(
        &mut self,
        profile: &ProfileId,
        refresh: bool,
    ) -> Option<Arc<()>> {
        if let Some(load) = self.extension_loads.get_mut(profile) {
            match &mut load.stage {
                ExtensionLoadStage::Listing { refresh: again } => {
                    *again |= refresh;
                    return None;
                }
                ExtensionLoadStage::ReadingManifests if !refresh => return None,
                ExtensionLoadStage::ReadingManifests => {}
            }
        }
        let request = Arc::new(());
        self.extension_loads.insert(
            profile.clone(),
            ExtensionLoad {
                request: request.clone(),
                stage: ExtensionLoadStage::Listing { refresh: false },
            },
        );
        Some(request)
    }

    fn advance_extension_load(&mut self, profile: &ProfileId, request: &Arc<()>) -> Option<bool> {
        let load = self.extension_loads.get_mut(profile)?;
        let ExtensionLoadStage::Listing { refresh } = load.stage else {
            return None;
        };
        if !Arc::ptr_eq(&load.request, request) {
            return None;
        }
        if refresh {
            self.extension_loads.remove(profile);
        } else {
            load.stage = ExtensionLoadStage::ReadingManifests;
        }
        Some(refresh)
    }

    pub(crate) fn finish_extension_load(&mut self, profile: &ProfileId, request: &Arc<()>) -> bool {
        let matches = self.extension_loads.get(profile).is_some_and(|load| {
            Arc::ptr_eq(&load.request, request)
                && matches!(load.stage, ExtensionLoadStage::ReadingManifests)
        });
        if matches {
            self.extension_loads.remove(profile);
        }
        matches
    }

    fn is_latest_extension_load(&self, profile: &ProfileId, request: &Arc<()>) -> bool {
        self.extension_loads
            .get(profile)
            .is_some_and(|load| Arc::ptr_eq(&load.request, request))
    }

    pub(crate) fn forget_extension_load(&mut self, profile: &ProfileId) {
        self.extension_watched.remove(profile);
        self.extension_loads.remove(profile);
        if self.extension_lists.remove(profile).is_some() {
            self.extension_lists_revision = self.extension_lists_revision.wrapping_add(1);
        }
        self.new_tab_pages.forget_extension_list(profile);
    }
}

impl AppCoordinator {
    fn extension_profile(&self, window: &WindowId) -> Option<(ProfileId, bool)> {
        let state = self.store.snapshot();
        let profile = state.window(window.as_str())?.profile_id.clone();
        if profile.is_incognito() {
            Some((profile.incognito_original(), true))
        } else {
            Some((profile, false))
        }
    }

    fn shown_tab(&self, window: &WindowId) -> Option<TabId> {
        self.store
            .snapshot()
            .active_tab(window.as_str())
            .map(|tab| tab.id.clone())
    }

    pub(crate) fn extension_list(&self, window: &WindowId) -> ExtensionList {
        let shown = self.shown_tab(window);
        let profile = self.extension_profile(window).map(|(profile, _)| profile);
        let cached = self.bridge.lock().toolbar_snapshots.get(window).cloned();
        match cached {
            Some((tab, list)) if tab == shown && list.loaded && list.profile == profile => list,
            Some((_, list)) => {
                self.schedule_snapshot(window);
                list
            }
            None => {
                self.schedule_snapshot(window);
                ExtensionList {
                    profile,
                    loaded: false,
                    items: Arc::default(),
                }
            }
        }
    }

    #[cfg(target_os = "macos")]
    pub(crate) fn menu_extensions(
        &self,
        state: &ardia_state::BrowserState,
    ) -> Vec<ardia_engine::macos::menu::MenuEntry> {
        let Some(window) = crate::menu_bridge::focused_window(state) else {
            return Vec::new();
        };
        let Some((profile, private)) = self.extension_profile(&window) else {
            return Vec::new();
        };
        let bridge = self.bridge.lock();
        bridge
            .extension_lists
            .get(&profile)
            .into_iter()
            .flat_map(|items| items.iter())
            .filter(|(item, incognito)| item.enabled && item.has_action && (!private || *incognito))
            .map(|(item, _)| ardia_engine::macos::menu::MenuEntry {
                id: item.id.clone(),
                title: item.name.clone(),
                current: false,
            })
            .collect()
    }

    fn schedule_snapshot(&self, window: &WindowId) {
        if !self.bridge.lock().snapshots_pending.insert(window.clone()) {
            return;
        }
        let window = window.clone();
        self.post(move |coordinator| coordinator.rebuild_snapshot(&window));
    }

    fn refresh_snapshots(&self) {
        let windows: Vec<WindowId> = self
            .bridge
            .lock()
            .toolbar_snapshots
            .keys()
            .cloned()
            .collect();
        for window in windows {
            self.schedule_snapshot(&window);
        }
    }

    fn rebuild_snapshot(&self, window: &WindowId) {
        self.bridge.lock().snapshots_pending.remove(window);
        if self.store.snapshot().window(window.as_str()).is_none() {
            self.bridge.lock().toolbar_snapshots.remove(window);
            return;
        }
        let shown = self.shown_tab(window);
        let list = self.build_extension_list(window, shown.as_ref());
        let changed = {
            let mut bridge = self.bridge.lock();
            let changed = bridge
                .toolbar_snapshots
                .get(window)
                .is_none_or(|(tab, known)| *tab != shown || *known != list);
            if list.loaded || !bridge.toolbar_snapshots.contains_key(window) {
                bridge
                    .toolbar_snapshots
                    .insert(window.clone(), (shown, list));
            }
            changed
        };
        if changed {
            self.signal.emit(HostTopics::EXTENSIONS);
        }
    }

    fn build_extension_list(&self, window: &WindowId, shown: Option<&TabId>) -> ExtensionList {
        let Some((profile, private)) = self.extension_profile(window) else {
            return ExtensionList::default();
        };
        let cached = self.bridge.lock().extension_lists.get(&profile).cloned();
        let Some(items) = cached else {
            self.fetch_extensions(&profile);
            return ExtensionList {
                profile: Some(profile),
                loaded: false,
                items: Arc::default(),
            };
        };
        let visible: Vec<ExtensionItem> = items
            .iter()
            .filter(|(_, incognito)| !private || *incognito)
            .map(|(item, _)| item.clone())
            .collect();
        let states = shown
            .map(|tab| self.tab_action_states(tab, &visible))
            .unwrap_or_default();
        ExtensionList {
            profile: Some(profile),
            loaded: true,
            items: Arc::new(with_action_states(&visible, &states)),
        }
    }

    fn tab_action_states(&self, tab: &TabId, items: &[ExtensionItem]) -> ExtensionActionStates {
        if let Some(known) = self.bridge.lock().runtime(tab).action_states.as_ref() {
            return known.clone();
        }
        let ids: Vec<String> = items
            .iter()
            .filter(|item| item.enabled && item.has_action)
            .map(|item| item.id.clone())
            .collect();
        let (Some(engine_tab), Some(engine)) = (self.engine_tab(tab), self.engine()) else {
            return ExtensionActionStates::new();
        };
        if ids.is_empty() {
            return ExtensionActionStates::new();
        }
        ardia_telemetry::counts::count("extension_action_state_requests");
        let states = engine
            .extension_action_states(engine_tab, &ids)
            .unwrap_or_else(|problem| {
                ardia_telemetry::counts::count("extension_action_state_failures");
                log::debug!("{tab} has no extension action states: {problem}");
                ExtensionActionStates::new()
            });
        self.bridge.lock().runtime_mut(tab).action_states = Some(states.clone());
        states
    }

    pub(crate) fn fetch_extensions(&self, profile: &ProfileId) {
        self.load_extensions(profile, false);
    }

    fn reload_extensions(&self, profile: &ProfileId) {
        self.load_extensions(profile, true);
    }

    fn load_extensions(&self, profile: &ProfileId, refresh: bool) {
        let (Some(engine), Some(dir)) = (self.engine(), self.service_profile_dir(profile)) else {
            return;
        };
        let (request, watch) = {
            let mut bridge = self.bridge.lock();
            let Some(request) = bridge.begin_extension_load(profile, refresh) else {
                return;
            };
            (request, bridge.extension_watched.insert(profile.clone()))
        };
        let services = Services::new(engine.as_ref(), &dir);
        if watch {
            let watching = services.extensions().watch_actions();
            self.spawn(async move {
                if let Err(problem) = watching.await {
                    log::debug!("extension actions aren't watched: {problem}");
                }
            });
        }
        let first_load = !profile.is_incognito()
            && EXTENSIONS_LOAD_REPORTED
                .lock()
                .insert(profile.as_str().to_owned());
        let health = first_load.then(|| services.extensions().load_health());
        let default_profile =
            self.store().snapshot().settings.default_profile_id == profile.as_str();
        let consent = crate::counted::token();
        let expected_folder =
            crate::reconcile::canonical_profile_folder(&self.store().snapshot(), profile);
        let expected_gen = self.bridge.lock().profile_generation(profile);
        let reply = services.extensions().list_summary();
        let me = self.weak();
        let profile = profile.clone();
        let data_dir = self.config.data_dir.clone();
        let profile_dir = dir.clone();
        self.spawn(async move {
            if let Some(health) = health
                && let Ok(health) = health.await
            {
                let valid = ardia_telemetry::consent::still_valid(consent.as_ref());
                let change = data_dir.as_deref().map(|dir| {
                    with_load_health(dir, |book| {
                        book.exchange(profile.as_str(), &health, consent.as_ref(), valid)
                    })
                });
                note_extensions_loaded(
                    &health,
                    default_profile,
                    change.unwrap_or_default(),
                    consent.as_ref(),
                );
            }
            let listed = reply.await;
            let Some(me) = me.upgrade() else {
                return;
            };
            let current_state = me.store().snapshot();
            if !current_state.profiles.contains_key(&profile)
                || crate::reconcile::canonical_profile_folder(&current_state, &profile)
                    != expected_folder
                || me.bridge.lock().profile_generation(&profile) != expected_gen
                || !me
                    .bridge
                    .lock()
                    .is_latest_extension_load(&profile, &request)
            {
                return;
            }
            let items = match &listed {
                Ok(value) => {
                    let all = parse_list(value, false);
                    note_extensions_installed(&profile, &all);
                    let private: Vec<String> = parse_list(value, true)
                        .into_iter()
                        .map(|item| item.id)
                        .collect();
                    all.into_iter()
                        .map(|item| {
                            let incognito = private.contains(&item.id);
                            (item, incognito)
                        })
                        .collect()
                }
                Err(problem) => {
                    log::warn!("the extensions of {profile} didn't load: {problem}");
                    Vec::new()
                }
            };
            {
                let mut bridge = me.bridge.lock();
                let Some(refresh) = bridge.advance_extension_load(&profile, &request) else {
                    return;
                };
                if refresh {
                    drop(bridge);
                    me.reload_extensions(&profile);
                    return;
                }
                bridge.extension_lists.insert(profile.clone(), items);
                bridge.extension_lists_revision = bridge.extension_lists_revision.wrapping_add(1);
                bridge.clear_profile_action_states(&current_state, &profile);
            }
            me.read_new_tab_list(&profile, listed.ok(), profile_dir, request);
            me.password_app_lists_changed();
            me.refresh_snapshots();
            #[cfg(target_os = "macos")]
            me.wake();
        });
    }

    pub(crate) fn extension_installed(&self, service: &ardia_engine::ServiceEvent) {
        let Some((profile, id)) = install_notice_identity(service) else {
            return;
        };
        let Some(name) = service.payload.get("name").and_then(Value::as_str) else {
            return;
        };
        let name: String = name
            .trim()
            .chars()
            .filter(|c| !c.is_control())
            .take(128)
            .collect();
        if name.is_empty() {
            return;
        }
        let state = self.store.snapshot();
        if !state.profiles.keys().any(|id| {
            !id.is_incognito() && crate::reconcile::canonical_profile_folder(&state, id) == profile
        }) {
            return;
        }
        self.extensions_changed(Some(profile));
        let mut bridge = self.bridge.lock();
        bridge.discard_install_notice(profile, id);
        if let Some((window, _)) = install_notice_window(&state, profile) {
            drop(bridge);
            self.show_extension_install_notice(window, &name);
            return;
        }
        let notices = bridge
            .extension_install_notices
            .entry(profile.to_owned())
            .or_default();
        if notices.len() == ardia_state::windows::MAX_TOASTS {
            notices.pop_front();
        }
        notices.push_back(crate::counted::Counted::new(ExtensionInstallNotice {
            id: id.to_owned(),
            name,
            lookup: None,
        }));
    }

    pub(crate) fn extension_install_invalidated(&self, service: &ardia_engine::ServiceEvent) {
        let Some((folder, id)) = install_notice_identity(service) else {
            return;
        };
        let mut bridge = self.bridge.lock();
        if service.payload.get("reason").and_then(Value::as_str) == Some("update") {
            if let Some(notice) = bridge
                .extension_install_notices
                .get_mut(folder)
                .and_then(|notices| notices.iter_mut().find(|notice| notice.get().id == id))
            {
                notice.get_mut().lookup = None;
            }
        } else {
            bridge.discard_install_notice(folder, id);
        }
    }

    fn show_extension_install_notice(&self, window: WindowId, name: &str) {
        self.notify_window(
            window,
            ardia_state::windows::ToastKind::Info,
            format!("{name} installed"),
        );
        ardia_telemetry::counts::count("extension_install_toasts");
    }

    pub(crate) fn show_extension_install_notices(&self, state: &ardia_state::BrowserState) {
        let folders: Vec<_> = self
            .bridge
            .lock()
            .extension_install_notices
            .keys()
            .cloned()
            .collect();
        for folder in folders {
            let Some((_, profile)) = install_notice_window(state, &folder) else {
                continue;
            };
            let (Some(engine), Some(dir)) = (self.engine(), self.service_profile_dir(&profile))
            else {
                continue;
            };
            let lookup = Arc::new(());
            {
                let mut bridge = self.bridge.lock();
                let Some(notices) = bridge.extension_install_notices.get_mut(&folder) else {
                    continue;
                };
                let mut fresh = false;
                for notice in notices
                    .iter_mut()
                    .filter(|notice| notice.get().lookup.is_none())
                {
                    notice.get_mut().lookup = Some(lookup.clone());
                    fresh = true;
                }
                if !fresh {
                    continue;
                }
            }
            let watching = Services::new(engine.as_ref(), &dir)
                .extensions()
                .watch_actions();
            let me = self.weak();
            self.spawn(async move {
                let _ = watching.await;
                let mut result = Services::new(engine.as_ref(), &dir)
                    .extensions()
                    .list_summary()
                    .await;
                if result.is_err() {
                    let _ = crate::counted::sleep_under(
                        "extension-install-notice",
                        INSTALL_NOTICE_RETRY_DELAY,
                    )
                    .await;
                    if me.strong_count() == 0 {
                        return;
                    }
                    result = Services::new(engine.as_ref(), &dir)
                        .extensions()
                        .list_summary()
                        .await;
                }
                let Some(me) = me.upgrade() else {
                    return;
                };
                if let Ok(value) = result {
                    let enabled = parse_list(&value, false)
                        .into_iter()
                        .filter(|item| item.enabled)
                        .map(|item| item.id)
                        .collect();
                    me.post(move |me| {
                        me.finish_extension_install_notices(&folder, &lookup, Some(enabled));
                    });
                } else {
                    me.finish_extension_install_notices(&folder, &lookup, None);
                }
            });
        }
    }

    fn finish_extension_install_notices(
        &self,
        folder: &str,
        lookup: &Arc<()>,
        enabled: Option<std::collections::HashSet<String>>,
    ) {
        let window = install_notice_window(&self.store.snapshot(), folder).map(|(id, _)| id);
        let mut ready = Vec::new();
        {
            let mut bridge = self.bridge.lock();
            let Some(pending) = bridge.extension_install_notices.get_mut(folder) else {
                return;
            };
            for mut notice in std::mem::take(pending) {
                if notice
                    .get()
                    .lookup
                    .as_ref()
                    .is_some_and(|ticket| Arc::ptr_eq(ticket, lookup))
                {
                    notice.get_mut().lookup = None;
                    if let Some(enabled) = &enabled {
                        if !enabled.contains(&notice.get().id) {
                            continue;
                        }
                        if window.is_some() {
                            ready.push(notice);
                            continue;
                        }
                    }
                }
                pending.push_back(notice);
            }
            if pending.is_empty() {
                bridge.extension_install_notices.remove(folder);
            }
        }
        if let Some(window) = window {
            for notice in ready {
                notice
                    .run(|notice| self.show_extension_install_notice(window.clone(), &notice.name));
            }
        }
    }

    pub(crate) fn extension_actions_changed(&self) {
        self.extension_actions_changed_at(std::time::Instant::now());
    }

    fn extension_actions_changed_at(&self, now: std::time::Instant) {
        let coalesce = std::time::Duration::from_millis(150);
        let plan = {
            let mut bridge = self.bridge.lock();
            bridge.clear_action_states();
            if bridge.toolbar_snapshots.is_empty() {
                return;
            }
            bridge.action_refresh.request(now, coalesce)
        };
        match plan {
            ActionRefreshPlan::Coalesced => {}
            ActionRefreshPlan::Schedule { wait, generation } => {
                if !self.later_under(
                    "ardia-extension-actions",
                    crate::counted::token(),
                    wait,
                    move |me| me.flush_extension_actions_changed(generation),
                ) {
                    self.flush_extension_actions_changed(generation);
                }
            }
            ActionRefreshPlan::Immediate => {
                ardia_telemetry::counts::count("extension_action_refreshes");
                self.refresh_snapshots();
            }
        }
    }

    fn flush_extension_actions_changed(&self, generation: u64) {
        let should_refresh = {
            let mut bridge = self.bridge.lock();
            if !bridge
                .action_refresh
                .take_scheduled(generation, std::time::Instant::now())
            {
                return;
            }
            bridge.clear_action_states();
            !bridge.toolbar_snapshots.is_empty()
        };
        if should_refresh {
            ardia_telemetry::counts::count("extension_action_refreshes");
            self.refresh_snapshots();
        }
    }

    pub(crate) fn pin_extension(&self, window: &WindowId, extension_id: &str, pinned: bool) {
        let Some((profile, _)) = self.extension_profile(window) else {
            return;
        };
        let (Some(engine), Some(dir)) = (self.engine(), self.service_profile_dir(&profile)) else {
            return;
        };
        if let Some(items) = self.bridge.lock().extension_lists.get_mut(&profile) {
            let next = items
                .iter()
                .filter_map(|(item, _)| item.pinned_index)
                .max()
                .map_or(0, |last| last + 1);
            if let Some((item, _)) = items.iter_mut().find(|(item, _)| item.id == extension_id) {
                item.pinned = pinned;
                item.pinned_index = pinned.then_some(next);
            }
        }
        self.refresh_snapshots();
        let reply = Services::new(engine.as_ref(), &dir)
            .extensions()
            .configure(extension_id, json!({ "pinned": pinned }));
        let me = self.weak();
        let id = extension_id.to_owned();
        self.spawn(async move {
            let configured = reply.await;
            let Some(me) = me.upgrade() else {
                return;
            };
            if let Err(problem) = configured {
                log::warn!(
                    "{id} couldn't be {}: {problem}",
                    if pinned { "pinned" } else { "unpinned" }
                );
            }
            {
                let mut bridge = me.bridge.lock();
                if bridge.extension_lists.remove(&profile).is_some() {
                    bridge.extension_lists_revision =
                        bridge.extension_lists_revision.wrapping_add(1);
                }
            }
            me.reload_extensions(&profile);
        });
    }

    pub(crate) fn run_extension_action(&self, tab: &TabId, extension_id: &str) {
        let Some(window) = self.window_of(tab) else {
            return;
        };
        let same = self
            .bridge
            .lock()
            .popups
            .get(&window)
            .is_some_and(|popup| popup.extension_id == extension_id);
        self.close_popup(&window);
        if same {
            return;
        }
        let (Some(engine_tab), Some(engine)) = (self.engine_tab(tab), self.engine()) else {
            log::debug!("{tab} has no page yet to run {extension_id}");
            return;
        };
        match engine.execute_extension_action(engine_tab, extension_id) {
            Ok(result) if result == "popup" => {
                self.open_extension_popup(&window, tab, extension_id)
            }
            Ok(result) if result == "sidePanel" => {
                self.flip_side_panel_on(&window, Some(tab.clone()), extension_id)
            }
            Ok(result) if result == "none" => {}
            Ok(result) => log::debug!("{extension_id} answered its click with {result}"),
            Err(problem) => log::warn!("{tab} couldn't run {extension_id}: {problem}"),
        }
    }

    pub(crate) fn open_extension_popup(&self, window: &WindowId, tab: &TabId, extension_id: &str) {
        let (Some(engine_tab), Some(engine), Some(engine_window), Some(profile)) = (
            self.engine_tab(tab),
            self.engine(),
            self.engine_window(window),
            self.engine_profile_of(tab),
        ) else {
            return;
        };
        let ids = [extension_id.to_owned()];
        let states = engine
            .extension_action_states(engine_tab, &ids)
            .unwrap_or_default();
        if self
            .store
            .snapshot()
            .window(window.as_str())
            .is_some_and(|w| w.profile_id.is_incognito())
        {
            ardia_telemetry::counts::count("private_window_extension_opens");
        }
        let Some(url) = popup_url(&states, extension_id) else {
            log::debug!("{extension_id} has no popup on {tab}");
            return;
        };
        let opened = match engine.open_extension_view(
            engine_window,
            &url,
            profile,
            ExtensionViewKind::Popup,
        ) {
            Ok(Some(opened)) => opened,
            Ok(None) => return,
            Err(problem) => {
                log::warn!("the popup of {extension_id} didn't open: {problem}");
                return;
            }
        };
        let name = self
            .extension_profile(window)
            .and_then(|(profile, _)| {
                self.bridge
                    .lock()
                    .extension_lists
                    .get(&profile)
                    .and_then(|items| items.iter().find(|(item, _)| item.id == extension_id))
                    .map(|(item, _)| item.name.clone())
            })
            .unwrap_or_else(|| extension_id.to_owned());
        {
            let mut bridge = self.bridge.lock();
            bridge.popup_tabs.insert(opened, window.clone());
            bridge.popups.insert(
                window.clone(),
                PopupEntry {
                    extension_id: extension_id.to_owned(),
                    name,
                    engine_tab: opened,
                    opened_on: tab.clone(),
                    size: POPUP_SIZE,
                    sized: false,
                },
            );
        }
        if self.hands_out_page_views()
            && let (Some(side), Ok(view)) = (self.side(), engine.native_view_handle(opened))
        {
            side.borrow_mut().views.insert(opened, view);
        }
        self.signal.emit(HostTopics::EXTENSIONS);
    }

    pub(crate) fn popup_view(&self, window: &WindowId) -> Option<ExtensionPopupView> {
        let entry = self.bridge.lock().popups.get(window).cloned()?;
        if self.shown_tab(window).as_ref() != Some(&entry.opened_on) {
            let window = window.clone();
            self.post(move |coordinator| coordinator.close_popup(&window));
            return None;
        }
        let view = self.side().and_then(|side| {
            side.borrow()
                .views
                .get(&entry.engine_tab)
                .map(ardia_engine::NativeView::handle)
        });
        Some(ExtensionPopupView {
            extension_id: entry.extension_id,
            name: entry.name,
            view,
            size: entry.size,
            sized: entry.sized,
        })
    }

    pub(crate) fn close_popup(&self, window: &WindowId) {
        let Some(entry) = self.bridge.lock().popups.remove(window) else {
            return;
        };
        self.bridge.lock().popup_tabs.remove(&entry.engine_tab);
        if let Some(side) = self.side() {
            let view = side.borrow_mut().views.remove(&entry.engine_tab);
            drop(view);
        }
        if let Some(engine) = self.engine()
            && let Err(problem) = engine.tab_command(entry.engine_tab, TabCommand::CloseNow)
        {
            log::debug!(
                "the popup of {} was already gone: {problem}",
                entry.extension_id
            );
        }
        self.signal.emit(HostTopics::EXTENSIONS);
    }

    pub(crate) fn uninstall_extension(&self, window: &WindowId, extension_id: &str) {
        let Some((profile, _)) = self.extension_profile(window) else {
            return;
        };
        let (Some(engine), Some(dir)) = (self.engine(), self.service_profile_dir(&profile)) else {
            return;
        };
        let open = self
            .bridge
            .lock()
            .popups
            .iter()
            .filter(|(_, popup)| popup.extension_id == extension_id)
            .map(|(window, _)| window.clone())
            .collect::<Vec<_>>();
        for window in open {
            self.close_popup(&window);
        }
        let panels: Vec<WindowId> = self
            .bridge
            .lock()
            .side_panels
            .iter()
            .filter(|(_, panel)| panel.extension_id == extension_id)
            .map(|(window, _)| window.clone())
            .collect();
        for window in panels {
            self.shut_side_panel(&window);
        }
        let reply = Services::new(engine.as_ref(), &dir)
            .extensions()
            .uninstall(extension_id);
        let me = self.weak();
        let id = extension_id.to_owned();
        self.spawn(async move {
            let removed = reply.await;
            let Some(me) = me.upgrade() else {
                return;
            };
            if let Err(problem) = removed {
                log::warn!("{id} couldn't be removed: {problem}");
            }
            {
                let mut bridge = me.bridge.lock();
                if bridge.extension_lists.remove(&profile).is_some() {
                    bridge.extension_lists_revision =
                        bridge.extension_lists_revision.wrapping_add(1);
                }
            }
            me.reload_extensions(&profile);
        });
    }

    pub(crate) fn reorder_extension(&self, window: &WindowId, extension_id: &str, to: usize) {
        if self
            .store
            .snapshot()
            .window(window.as_str())
            .is_none_or(|w| w.profile_id.is_incognito())
        {
            return;
        }
        let Some((profile, _)) = self.extension_profile(window) else {
            return;
        };
        let (Some(engine), Some(dir)) = (self.engine(), self.service_profile_dir(&profile)) else {
            return;
        };
        let moved = {
            let mut bridge = self.bridge.lock();
            let Some(items) = bridge.extension_lists.get_mut(&profile) else {
                return;
            };
            let mut shown: Vec<(String, Option<u32>)> = items
                .iter()
                .filter(|(item, _)| item.enabled && item.pinned)
                .map(|(item, _)| (item.id.clone(), item.pinned_index))
                .collect();
            shown.sort_by_key(|(_, index)| index.unwrap_or(u32::MAX));
            let Some((slots, pinned_index)) =
                ardia_ui::host_data::moved_toolbar_order(&shown, extension_id, to)
            else {
                return;
            };
            for (item, _) in items.iter_mut() {
                if let Some((_, slot)) = slots.iter().find(|(id, _)| *id == item.id) {
                    item.pinned_index = Some(*slot);
                }
            }
            pinned_index
        };
        self.refresh_snapshots();
        let reply = Services::new(engine.as_ref(), &dir)
            .extensions()
            .configure(extension_id, json!({ "pinnedIndex": moved }));
        let me = self.weak();
        let id = extension_id.to_owned();
        self.spawn(async move {
            let configured = reply.await;
            let Some(me) = me.upgrade() else {
                return;
            };
            if let Err(problem) = configured {
                log::warn!("{id} couldn't move: {problem}");
                let mut bridge = me.bridge.lock();
                if bridge.extension_lists.remove(&profile).is_some() {
                    bridge.extension_lists_revision =
                        bridge.extension_lists_revision.wrapping_add(1);
                }
                drop(bridge);
                me.reload_extensions(&profile);
            }
        });
    }

    pub(crate) fn flip_side_panel(&self, window: &WindowId, extension_id: &str) {
        self.flip_side_panel_on(window, self.panel_page(window), extension_id);
    }

    fn flip_side_panel_on(&self, window: &WindowId, page: Option<TabId>, extension_id: &str) {
        let stale = self
            .bridge
            .lock()
            .side_panels
            .get(window)
            .is_some_and(|panel| panel.extension_id == extension_id && panel.synced_for != page);
        if stale {
            self.sync_side_panel_on(window, page.clone());
        }
        let showing = self
            .bridge
            .lock()
            .side_panels
            .get(window)
            .is_some_and(|panel| panel.extension_id == extension_id && !panel.hidden);
        let shown_page = self
            .panel_page(window)
            .filter(|shown| page.as_ref() != Some(shown));
        if showing {
            self.close_side_panel_on(window, page);
            if shown_page.is_some() {
                self.close_side_panel_on(window, shown_page);
            }
        } else {
            self.open_side_panel(window, page, extension_id);
            if let Some(shown) = shown_page
                && let Some(entry) = self.bridge.lock().side_panels.get_mut(window)
            {
                entry.closed_tabs.remove(&shown);
            }
        }
    }

    pub(crate) fn side_panel_requested(&self, tab: Option<EngineTabId>, panel: &Value) {
        let Some(window) = tab
            .and_then(|tab| self.state_tab(tab))
            .and_then(|tab| self.window_of(&tab))
        else {
            return;
        };
        let extension_id = text(panel, "extensionId");
        if extension_id.is_empty() {
            return;
        }
        if flag(panel, "open") {
            self.open_side_panel(&window, self.panel_page(&window), &extension_id);
        } else if self
            .bridge
            .lock()
            .side_panels
            .get(&window)
            .is_some_and(|entry| entry.extension_id == extension_id)
        {
            self.shut_side_panel(&window);
        }
    }

    fn panel_page(&self, window: &WindowId) -> Option<TabId> {
        let state = self.store.snapshot();
        state
            .shown_peek(window.as_str())
            .map(|peek| peek.tab_id.clone())
            .or_else(|| state.active_tab(window.as_str()).map(|tab| tab.id.clone()))
    }

    fn open_side_panel(&self, window: &WindowId, page: Option<TabId>, extension_id: &str) {
        let reopening = self
            .bridge
            .lock()
            .side_panels
            .get(window)
            .is_none_or(|panel| panel.extension_id != extension_id);
        if reopening {
            self.shut_side_panel(window);
            self.bridge.lock().side_panels.insert(
                window.clone(),
                SidePanelEntry {
                    extension_id: extension_id.to_owned(),
                    hidden: true,
                    ..SidePanelEntry::default()
                },
            );
        }
        if let Some(tab) = &page
            && let Some(entry) = self.bridge.lock().side_panels.get_mut(window)
        {
            entry.closed_tabs.remove(tab);
        }
        self.sync_side_panel_on(window, page);
    }

    pub(crate) fn close_side_panel_on_tab(&self, window: &WindowId) {
        self.close_side_panel_on(window, self.panel_page(window));
    }

    fn close_side_panel_on(&self, window: &WindowId, tab: Option<TabId>) {
        let others = {
            let state = self.store.snapshot();
            let mut bridge = self.bridge.lock();
            let Some(entry) = bridge.side_panels.get_mut(window) else {
                return;
            };
            let Some(tab) = tab.or_else(|| entry.tab.clone()) else {
                drop(bridge);
                self.shut_side_panel(window);
                return;
            };
            entry.shown_tabs.remove(&tab);
            entry.closed_tabs.insert(tab);
            entry.shown_tabs.iter().any(|id| {
                state
                    .tab(id.as_str())
                    .is_some_and(|t| &t.window_id == window)
            })
        };
        if others {
            self.hide_side_panel(window);
        } else {
            self.shut_side_panel(window);
        }
    }

    fn hide_side_panel(&self, window: &WindowId) {
        let changed = self
            .bridge
            .lock()
            .side_panels
            .get_mut(window)
            .is_some_and(|entry| !std::mem::replace(&mut entry.hidden, true));
        if changed {
            self.signal.emit(HostTopics::EXTENSIONS);
        }
    }

    fn sync_side_panel(&self, window: &WindowId) {
        self.sync_side_panel_on(window, self.panel_page(window));
    }

    fn sync_side_panel_on(&self, window: &WindowId, page: Option<TabId>) {
        let Some((extension_id, closed)) = ({
            let mut bridge = self.bridge.lock();
            bridge.side_panels.get_mut(window).map(|entry| {
                entry.synced_for = page.clone();
                (
                    entry.extension_id.clone(),
                    page.as_ref().is_some_and(|t| entry.closed_tabs.contains(t)),
                )
            })
        }) else {
            return;
        };
        if closed {
            self.hide_side_panel(window);
            return;
        }
        let Some(tab) = page else {
            return;
        };
        let (Some(engine_tab), Some(engine), Some(engine_window), Some(profile)) = (
            self.engine_tab(&tab),
            self.engine(),
            self.engine_window(window),
            self.engine_profile_of(&tab),
        ) else {
            return;
        };
        let url = match engine.side_panel_url(engine_tab, &extension_id) {
            Ok(Some(url)) if url.starts_with("chrome-extension://") => Some(url),
            Ok(_) => None,
            Err(problem) => {
                log::warn!("the side panel of {extension_id} isn't available: {problem}");
                None
            }
        };
        let Some(url) = url else {
            log::debug!("{extension_id} has no side panel on {tab}");
            let none_left = {
                let mut bridge = self.bridge.lock();
                bridge.side_panels.get_mut(window).is_some_and(|entry| {
                    entry.shown_tabs.remove(&tab);
                    entry.cards.is_empty()
                })
            };
            if none_left {
                self.shut_side_panel(window);
            } else {
                self.hide_side_panel(window);
            }
            return;
        };
        let (warm, kept_for_tab) = self
            .bridge
            .lock()
            .side_panels
            .get(window)
            .and_then(|entry| {
                let card = entry.cards.iter().find(|card| card.url == url)?;
                let switched_back = entry.tab.as_ref() != Some(&tab) && card.owners.contains(&tab);
                Some((Some(card.engine_tab), switched_back))
            })
            .unwrap_or((None, false));
        if kept_for_tab {
            ardia_telemetry::counts::count("side_panels_kept_on_switch");
        }
        let opened = match warm {
            Some(opened) => opened,
            None => match engine.open_extension_view(
                engine_window,
                &url,
                profile,
                ExtensionViewKind::SidePanel,
            ) {
                Ok(Some(opened)) => {
                    if self.hands_out_page_views()
                        && let (Some(side), Ok(view)) =
                            (self.side(), engine.native_view_handle(opened))
                    {
                        side.borrow_mut().views.insert(opened, view);
                    }
                    self.bridge.lock().popup_tabs.insert(opened, window.clone());
                    opened
                }
                Ok(None) => return,
                Err(problem) => {
                    log::warn!("the side panel of {extension_id} didn't open: {problem}");
                    return;
                }
            },
        };
        let dropped = {
            let state = self.store.snapshot();
            let mut bridge = self.bridge.lock();
            let Some(entry) = bridge.side_panels.get_mut(window) else {
                return;
            };
            entry.shown_tabs.insert(tab.clone());
            if !entry.cards.iter().any(|card| card.engine_tab == opened) {
                entry.cards.push(SidePanelCard {
                    url,
                    engine_tab: opened,
                    owners: Default::default(),
                });
            }
            for card in &mut entry.cards {
                card.owners.remove(&tab);
                if card.engine_tab == opened {
                    card.owners.insert(tab.clone());
                }
            }
            let live = |id: &TabId| {
                state
                    .tab(id.as_str())
                    .is_some_and(|t| &t.window_id == window)
            };
            let closed = entry.closed_tabs.clone();
            let mut dropped = Vec::new();
            entry.cards.retain(|card| {
                let kept = card.engine_tab == opened
                    || card
                        .owners
                        .iter()
                        .any(|id| live(id) && !closed.contains(id));
                if !kept {
                    dropped.push(card.engine_tab);
                }
                kept
            });
            entry.engine_tab = Some(opened);
            entry.tab = Some(tab);
            entry.hidden = false;
            for gone in &dropped {
                bridge.popup_tabs.remove(gone);
            }
            dropped
        };
        for gone in dropped {
            self.close_panel_view(gone);
        }
        self.signal.emit(HostTopics::EXTENSIONS);
    }

    fn close_panel_view(&self, engine_tab: EngineTabId) {
        if let Some(side) = self.side() {
            let view = side.borrow_mut().views.remove(&engine_tab);
            drop(view);
        }
        if let Some(engine) = self.engine()
            && let Err(problem) = engine.tab_command(engine_tab, TabCommand::CloseNow)
        {
            log::debug!("the side panel was already gone: {problem}");
        }
    }

    pub(crate) fn shut_side_panel(&self, window: &WindowId) {
        let Some(entry) = self.bridge.lock().side_panels.remove(window) else {
            return;
        };
        for card in &entry.cards {
            self.bridge.lock().popup_tabs.remove(&card.engine_tab);
            self.close_panel_view(card.engine_tab);
        }
        self.signal.emit(HostTopics::EXTENSIONS);
    }

    pub(crate) fn side_panel_wanted(&self, window: &WindowId) -> bool {
        self.bridge.lock().side_panels.contains_key(window)
    }

    pub(crate) fn side_panel_view(
        &self,
        window: &WindowId,
    ) -> Option<ardia_ui::host_data::SidePanelView> {
        let page = self.panel_page(window);
        let stale = self
            .bridge
            .lock()
            .side_panels
            .get(window)
            .is_some_and(|entry| entry.synced_for != page && !entry.sync_queued);
        if stale {
            if let Some(entry) = self.bridge.lock().side_panels.get_mut(window) {
                entry.sync_queued = true;
            }
            let window = window.clone();
            self.post(move |me| {
                if let Some(entry) = me.bridge.lock().side_panels.get_mut(&window) {
                    entry.sync_queued = false;
                }
                me.sync_side_panel(&window);
            });
        }
        let entry = self
            .bridge
            .lock()
            .side_panels
            .get(window)
            .filter(|entry| !entry.hidden && entry.engine_tab.is_some())
            .cloned()?;
        let raw = self.extension_profile(window).and_then(|(profile, _)| {
            self.bridge
                .lock()
                .extension_lists
                .get(&profile)
                .and_then(|items| {
                    items
                        .iter()
                        .find(|(item, _)| item.id == entry.extension_id)
                        .map(|(item, _)| item.clone())
                })
        });
        let item = raw.as_ref();
        let title = item
            .map(|item| {
                if item.action_title.is_empty() {
                    item.name.clone()
                } else {
                    item.action_title.clone()
                }
            })
            .filter(|title| !title.is_empty())
            .unwrap_or_else(|| "Extension".to_owned());
        let view = entry.engine_tab.and_then(|engine_tab| {
            self.side().and_then(|side| {
                side.borrow()
                    .views
                    .get(&engine_tab)
                    .map(ardia_engine::NativeView::handle)
            })
        });
        Some(ardia_ui::host_data::SidePanelView {
            extension_id: entry.extension_id,
            title,
            icon: item.and_then(|item| item.icon.clone()),
            view,
        })
    }

    pub(crate) fn install_prompt_for(
        &self,
        window: &WindowId,
    ) -> Option<ardia_ui::host_data::ExtensionInstallView> {
        let focused = self.store.snapshot().focus_order.first().cloned();
        self.held_prompts()
            .into_iter()
            .find_map(|event| match event {
                ardia_engine::EngineEvent::ExtensionInstallPrompt { tab, prompt, .. } => {
                    let owner = match tab {
                        Some(tab) => self.state_tab(tab).and_then(|tab| self.window_of(&tab)),
                        None => focused.clone(),
                    };
                    (owner.as_ref() == Some(window)).then(|| {
                        ardia_ui::host_data::ExtensionInstallView {
                            request_id: prompt.request_id.clone(),
                            name: prompt.name.clone(),
                            kind: prompt.kind.clone(),
                            icon: image_of(&prompt.icon),
                            permissions: prompt.permissions.clone(),
                        }
                    })
                }
                _ => None,
            })
    }

    pub(crate) fn drop_tab_held_prompts(&self, tab: EngineTabId) {
        let dropped = self.bridge.lock().prompts.forget_engine_tab(tab);
        self.decline_held_app_links(dropped.external_apps);
        if !dropped.installs.is_empty() {
            if let Some(engine) = self.engine() {
                for request_id in &dropped.installs {
                    if let Err(problem) = engine.resolve_extension_install(request_id, false) {
                        log::debug!(
                            "the cancelled extension install prompt was already gone: {problem}"
                        );
                    }
                }
            }
            self.signal.emit(HostTopics::EXTENSIONS);
        }
        if dropped.cast {
            self.signal.emit(HostTopics::CAST);
        }
        if dropped.page {
            self.signal.emit(HostTopics::PAGE);
        }
    }

    pub(crate) fn install_dropped_crx(&self, window: &WindowId, path: &str) {
        let Some((profile, false)) = self.extension_profile(window) else {
            return;
        };
        self.stage_crx_install(&profile, None, path);
    }

    fn stage_crx_install(&self, profile: &ProfileId, tab: Option<EngineTabId>, path: &str) {
        let (Some(_), Some(dir), Some(data)) = (
            self.engine(),
            self.service_profile_dir(profile),
            self.config.data_dir.clone(),
        ) else {
            return;
        };
        let active = self.bridge.lock().crx_installs.clone();
        let Some(slot) = CrxInstallSlot::reserve(active) else {
            ardia_telemetry::counts::count("dropped_crx_refused");
            self.notify(
                ardia_state::windows::ToastKind::Error,
                "Too many extension installs. Finish one and try again.".to_owned(),
            );
            return;
        };
        let source = std::path::PathBuf::from(path);
        let profile = profile.clone();
        let me = self.weak();
        let token = crate::counted::token();
        let posted = token.clone();
        let started = crate::counted::thread_under("crx-staging", token, move || {
            let staged =
                stage_dropped_crx(&source, &data.join(DROPPED_CRX_FOLDER), MAX_DROPPED_CRX)
                    .map(|file| (file, slot));
            if staged.is_err() {
                ardia_telemetry::counts::count("dropped_crx_refused");
            }
            if let Some(me) = me.upgrade() {
                me.post_under(posted, move |me| {
                    me.install_staged_crx(staged, &profile, &dir, tab)
                });
            }
        });
        if let Err(problem) = started {
            self.notify(
                ardia_state::windows::ToastKind::Error,
                format!("Couldn't add the extension: {problem}"),
            );
        }
    }

    pub(crate) fn reclaim_dropped_crx_at_launch(&self) {
        let Some(data) = self.config.data_dir.clone() else {
            return;
        };
        let started =
            crate::counted::thread_under("crx-reclaim", crate::counted::token(), move || {
                match reclaim_dropped_crx_staging(&data.join(DROPPED_CRX_FOLDER)) {
                    Ok(reclaimed) => ardia_telemetry::counts::add(
                        "dropped_crx_staging_reclaimed",
                        reclaimed as u64,
                    ),
                    Err(problem) => {
                        log::warn!("abandoned staged extensions weren't reclaimed: {problem}")
                    }
                }
            });
        if let Err(problem) = started {
            log::warn!("abandoned staged extensions weren't reclaimed: {problem}");
        }
    }

    fn page_drop_target(&self, tab: EngineTabId) -> Option<(ProfileId, i32)> {
        let info = self.engine()?.tab_info(tab).ok()?;
        if info.closed || info.tab_id <= 0 {
            return None;
        }
        match self.profile_owner(info.profile?)?.owner {
            crate::maps::ProfileOwner::Regular(profile) => Some((profile, info.tab_id)),
            crate::maps::ProfileOwner::Private(_) => None,
        }
    }

    pub(crate) fn install_crx_dropped_on_page(&self, tab: Option<EngineTabId>, paths: &[String]) {
        let Some(tab) = tab else {
            return;
        };
        let Some((profile, _)) = self.page_drop_target(tab) else {
            return;
        };
        if paths.len() > 16 || paths.iter().map(String::len).sum::<usize>() > 128 * 1024 {
            ardia_telemetry::counts::count("dropped_crx_refused");
            return;
        }
        for path in ardia_ui::host_data::crx_paths(paths) {
            ardia_telemetry::counts::count("dropped_crx_from_pages");
            self.stage_crx_install(&profile, Some(tab), &path);
        }
    }

    fn install_staged_crx(
        &self,
        staged: std::io::Result<(StagedCrx, CrxInstallSlot)>,
        profile: &ProfileId,
        dir: &str,
        tab: Option<EngineTabId>,
    ) {
        let staged = match staged {
            Ok(staged) => staged,
            Err(problem) => {
                self.notify(
                    ardia_state::windows::ToastKind::Error,
                    format!("Couldn't add the extension: {problem}"),
                );
                return;
            }
        };
        let Some(engine) = self.engine() else {
            return;
        };
        let tab_id = if let Some(tab) = tab {
            let Some((owner, tab_id)) = self.page_drop_target(tab) else {
                return;
            };
            if &owner != profile {
                return;
            }
            Some(tab_id)
        } else {
            None
        };
        let (staged, slot) = staged;
        let folder = dir.to_owned();
        let reply = Services::new(engine.as_ref(), dir)
            .extensions()
            .install_crx(&staged.file.to_string_lossy(), tab_id);
        let me = self.weak();
        self.spawn(async move {
            let installed = reply.await;
            drop((staged, slot));
            let Some(me) = me.upgrade() else {
                return;
            };
            match installed {
                Ok(result) if result["canceled"].as_bool() == Some(true) => {}
                Ok(_) => me.extensions_changed(Some(&folder)),
                Err(problem) => me.notify(
                    ardia_state::windows::ToastKind::Error,
                    format!("Couldn't add the extension: {problem}"),
                ),
            }
        });
    }

    pub(crate) fn answer_install(&self, request_id: &str, accepted: bool) {
        if let Some(engine) = self.engine()
            && let Err(problem) = engine.resolve_extension_install(request_id, accepted)
        {
            log::warn!("the extension install answer didn't reach the engine: {problem}");
        }
        self.bridge
            .lock()
            .prompts
            .release(&ardia_engine::PromptKey::ExtensionInstall(
                request_id.to_owned(),
            ));
        self.signal.emit(HostTopics::EXTENSIONS);
        if accepted {
            self.extensions_changed(None);
        }
    }

    pub(crate) fn is_popup_tab(&self, tab: EngineTabId) -> bool {
        self.bridge.lock().popup_tabs.contains_key(&tab)
    }

    pub(crate) fn popup_tab_gone(&self, tab: EngineTabId) {
        let window = self.bridge.lock().popup_tabs.remove(&tab);
        let Some(window) = window else {
            return;
        };
        let removed = {
            let mut bridge = self.bridge.lock();
            let popup = match bridge.popups.get(&window) {
                Some(entry) if entry.engine_tab == tab => bridge.popups.remove(&window).is_some(),
                _ => false,
            };
            let panel = match bridge.side_panels.get_mut(&window) {
                Some(entry) if entry.cards.iter().any(|card| card.engine_tab == tab) => {
                    entry.cards.retain(|card| card.engine_tab != tab);
                    if entry.engine_tab == Some(tab) {
                        entry.engine_tab = None;
                        entry.hidden = true;
                    }
                    if entry.cards.is_empty() {
                        bridge.side_panels.remove(&window);
                    }
                    true
                }
                _ => false,
            };
            popup || panel
        };
        if let Some(side) = self.side() {
            let view = side.borrow_mut().views.remove(&tab);
            drop(view);
        }
        if removed {
            self.signal.emit(HostTopics::EXTENSIONS);
        }
    }

    pub(crate) fn popup_resized(&self, tab: EngineTabId, width: f64, height: f64) {
        let changed = {
            let mut bridge = self.bridge.lock();
            let Some(window) = bridge.popup_tabs.get(&tab).cloned() else {
                return;
            };
            match bridge.popups.get_mut(&window) {
                Some(entry) if width.is_finite() && height.is_finite() => {
                    entry.size = (width as f32, height as f32);
                    entry.sized = true;
                    true
                }
                _ => false,
            }
        };
        if changed {
            self.signal.emit(HostTopics::EXTENSIONS);
        }
    }
}

static EXTENSIONS_LOAD_REPORTED: parking_lot::Mutex<std::collections::BTreeSet<String>> =
    parking_lot::Mutex::new(std::collections::BTreeSet::new());

static EXTENSIONS_KNOWN: parking_lot::Mutex<
    std::collections::BTreeMap<String, std::collections::BTreeSet<String>>,
> = parking_lot::Mutex::new(std::collections::BTreeMap::new());

const EXTENSION_DISABLE_REASONS: [(&str, &str); 9] = [
    ("user", "disabled_user"),
    ("permissions", "disabled_permissions"),
    ("corrupted", "disabled_corrupted"),
    ("developer", "disabled_developer"),
    ("unsupported", "disabled_unsupported"),
    ("policy", "disabled_policy"),
    ("external", "disabled_external"),
    ("reload", "disabled_reload"),
    ("other", "disabled_other"),
];

const ICLOUD_PASSWORDS_IDS: [&str; 2] = [
    "pejdijmoenmkgeppbflobdenhhabjlaj",
    "mfbcdcnpokpoajjciilocoachedjkima",
];

pub const LOAD_HEALTH_DOC: &str = "extensions-load-health.json";
const LOAD_HEALTH_VERSION: u64 = 2;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LastLoad {
    pub dropped: u64,
    pub enabled: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LoadChange {
    pub dropped_new: u64,
    pub enabled_last_launch: i64,
}

impl Default for LoadChange {
    fn default() -> Self {
        load_change(None, 0)
    }
}

pub fn load_change(last: Option<LastLoad>, dropped: u64) -> LoadChange {
    match last {
        Some(last) => LoadChange {
            dropped_new: dropped.saturating_sub(last.dropped),
            enabled_last_launch: i64::try_from(last.enabled).unwrap_or(i64::MAX),
        },
        None => LoadChange {
            dropped_new: 0,
            enabled_last_launch: -1,
        },
    }
}

fn saved_count(value: Option<&Value>) -> Option<u64> {
    let number = value?.as_f64()?;
    (number >= 0.0 && number.fract() == 0.0 && number <= 9_007_199_254_740_991.0)
        .then_some(number as u64)
}

fn health_count(value: Option<&Value>) -> u64 {
    value.and_then(Value::as_u64).unwrap_or(0)
}

#[derive(Debug, Default, PartialEq)]
pub struct LastLoads {
    pub consent: Option<String>,
    pub loads: std::collections::BTreeMap<String, LastLoad>,
}

pub fn parse_last_loads(json: Option<&str>) -> LastLoads {
    let mut out = LastLoads::default();
    let Some(doc) = json.and_then(|json| serde_json::from_str::<Value>(json).ok()) else {
        return out;
    };
    let Some(fields) = doc.as_object() else {
        return out;
    };
    let version = match fields.get("version") {
        None => 0,
        Some(stamp) => match saved_count(Some(stamp)) {
            Some(version) => version,
            None => return out,
        },
    };
    if version > LOAD_HEALTH_VERSION {
        return out;
    }
    let consent = if version == 1 {
        None
    } else {
        fields.get("consent")
    };
    let Some(consent) = consent
        .and_then(Value::as_str)
        .filter(|consent| !consent.is_empty())
    else {
        return out;
    };
    out.consent = Some(consent.to_owned());
    if let Some(profiles) = fields.get("profiles").and_then(Value::as_object) {
        for (profile, value) in profiles {
            let (Some(dropped), Some(enabled)) = (
                saved_count(value.get("dropped")),
                saved_count(value.get("enabled")),
            ) else {
                continue;
            };
            out.loads
                .insert(profile.clone(), LastLoad { dropped, enabled });
        }
    }
    out
}

pub struct LoadHealthBook {
    path: std::path::PathBuf,
    saved: Option<LastLoads>,
}

impl LoadHealthBook {
    pub fn at(dir: &std::path::Path) -> LoadHealthBook {
        LoadHealthBook {
            path: dir.join(LOAD_HEALTH_DOC),
            saved: None,
        }
    }

    fn saved(&mut self) -> &mut LastLoads {
        let path = &self.path;
        self.saved
            .get_or_insert_with(|| parse_last_loads(std::fs::read_to_string(path).ok().as_deref()))
    }

    pub fn last_load(
        &mut self,
        profile: &str,
        consent: Option<&ardia_telemetry::Consent>,
        valid: bool,
    ) -> Option<LastLoad> {
        let consent = consent.filter(|_| valid)?;
        let saved = self.saved();
        (saved.consent.as_deref() == Some(consent.epoch()))
            .then(|| saved.loads.get(profile).copied())
            .flatten()
    }

    pub fn remember(
        &mut self,
        profile: &str,
        load: LastLoad,
        consent: Option<&ardia_telemetry::Consent>,
        valid: bool,
    ) {
        let Some(consent) = consent.filter(|_| valid) else {
            return;
        };
        let path = self.path.clone();
        let saved = self.saved();
        if saved.consent.as_deref() != Some(consent.epoch()) {
            saved.consent = Some(consent.epoch().to_owned());
            saved.loads.clear();
        }
        saved.loads.insert(profile.to_owned(), load);
        let profiles: serde_json::Map<String, Value> = saved
            .loads
            .iter()
            .map(|(profile, load)| {
                (
                    profile.clone(),
                    json!({"dropped": load.dropped, "enabled": load.enabled}),
                )
            })
            .collect();
        let doc = json!({"consent": consent.epoch(), "profiles": profiles, "version": LOAD_HEALTH_VERSION});
        if let Err(problem) = std::fs::write(&path, doc.to_string()) {
            log::debug!("the extensions load health baseline wasn't saved: {problem}");
        }
    }

    pub fn exchange(
        &mut self,
        profile: &str,
        health: &Value,
        consent: Option<&ardia_telemetry::Consent>,
        valid: bool,
    ) -> LoadChange {
        let dropped = health_count(health.get("dropped"));
        let enabled = health_count(health.get("enabled"));
        let change = load_change(self.last_load(profile, consent, valid), dropped);
        self.remember(profile, LastLoad { dropped, enabled }, consent, valid);
        change
    }
}

fn with_load_health<R>(dir: &std::path::Path, run: impl FnOnce(&mut LoadHealthBook) -> R) -> R {
    static BOOKS: parking_lot::Mutex<
        std::collections::BTreeMap<std::path::PathBuf, LoadHealthBook>,
    > = parking_lot::Mutex::new(std::collections::BTreeMap::new());
    let mut books = BOOKS.lock();
    let book = books
        .entry(dir.to_path_buf())
        .or_insert_with(|| LoadHealthBook::at(dir));
    run(book)
}

fn note_extensions_loaded(
    health: &Value,
    default_profile: bool,
    change: LoadChange,
    consent: Option<&ardia_telemetry::Consent>,
) {
    let count = |value: Option<&Value>| health_count(value);
    let mut props = serde_json::Map::new();
    props.insert(
        "profile_kind".into(),
        json!(if default_profile { "default" } else { "other" }),
    );
    props.insert("dropped".into(), json!(count(health.get("dropped"))));
    props.insert("enabled".into(), json!(count(health.get("enabled"))));
    props.insert("dropped_new".into(), json!(change.dropped_new));
    props.insert(
        "enabled_last_launch".into(),
        json!(change.enabled_last_launch),
    );
    for (reason, field) in EXTENSION_DISABLE_REASONS {
        props.insert(
            field.into(),
            json!(count(health.pointer(&format!("/disabled/{reason}")))),
        );
    }
    ardia_telemetry::capture_for("extensions_loaded", props, consent);
}

fn note_extensions_installed(profile: &ProfileId, listed: &[ExtensionItem]) {
    let ids: std::collections::BTreeSet<String> =
        listed.iter().map(|item| item.id.clone()).collect();
    let before = EXTENSIONS_KNOWN
        .lock()
        .insert(profile.as_str().to_owned(), ids.clone());
    let Some(before) = before else {
        return;
    };
    for id in ids.difference(&before) {
        let mut props = serde_json::Map::new();
        if ICLOUD_PASSWORDS_IDS.contains(&id.as_str()) {
            props.insert("icloud_passwords".into(), json!(true));
            props.insert(
                "apple_helper_allowed".into(),
                json!(crate::webkit::passkeys::entitled()),
            );
        }
        ardia_telemetry::capture("extension_installed", props);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(unix)]
    use ardia_engine::BrowserEngine;

    fn queued_extension_confirmation(enabled: Option<bool>, retry_succeeds: Option<bool>) {
        use ardia_state::actions::Action;
        use ardia_state::windows::WindowKind;

        let world = crate::tab_lifecycle::tests::World::new(0);
        let profile = world
            .app
            .store()
            .dispatch(Action::CreateProfile {
                name: "Work".into(),
                color: None,
                icon: None,
            })
            .unwrap()
            .profile
            .unwrap();
        let state = world.app.store().snapshot();
        let folder = crate::reconcile::canonical_profile_folder(&state, &profile);
        let event = ardia_engine::ServiceEvent {
            topic: "extensionInstalled".into(),
            profile: Some(format!("/chromium/{folder}")),
            off_the_record: false,
            payload: json!({"id": "b".repeat(32), "name": "Work extension"}),
        };
        world.app.extension_installed(&event);
        world.app.extension_installed(&event);
        let pending = world.app.bridge.lock().extension_install_notices[&folder].len();
        assert_eq!(pending, 1);
        let lookup_fails = Arc::new(std::sync::atomic::AtomicBool::new(retry_succeeds.is_some()));
        let lookup_fails_in_handler = lookup_fails.clone();
        world
            .engine
            .set_service_handler("ac_extensions_list", move |_, _| {
                if lookup_fails_in_handler.load(Ordering::Relaxed) {
                    return Err(ardia_engine::EngineError::Cancelled);
                }
                let extensions = enabled
                    .into_iter()
                    .map(|enabled| {
                        json!({
                            "id": "b".repeat(32),
                            "name": "Work extension",
                            "enabled": enabled,
                        })
                    })
                    .collect::<Vec<_>>();
                Ok(json!({"extensions": extensions}))
            });
        let window = world
            .app
            .store()
            .dispatch(Action::OpenWindow {
                kind: WindowKind::Main,
                profile: Some(profile),
                url: None,
                frame: None,
            })
            .unwrap()
            .window
            .unwrap();
        world.pump();
        if let Some(retry_succeeds) = retry_succeeds {
            let state = world.app.store().snapshot();
            assert!(
                state
                    .window(window.as_str())
                    .unwrap()
                    .chrome
                    .toasts
                    .is_empty()
            );
            lookup_fails.store(!retry_succeeds, Ordering::Relaxed);
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
            loop {
                world.app.poll_parked();
                if retry_succeeds {
                    world.pump();
                }
                let state = world.app.store().snapshot();
                let pending = world
                    .app
                    .bridge
                    .lock()
                    .extension_install_notices
                    .get(&folder)
                    .is_some_and(|notices| {
                        notices.iter().all(|notice| notice.get().lookup.is_none())
                    });
                let has_toast = !state
                    .window(window.as_str())
                    .unwrap()
                    .chrome
                    .toasts
                    .is_empty();
                if pending || has_toast {
                    assert_eq!(has_toast, retry_succeeds);
                    break;
                }
                assert!(
                    std::time::Instant::now() < deadline,
                    "extension lookup retry did not finish"
                );
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            if !retry_succeeds {
                assert_eq!(
                    world.app.bridge.lock().extension_install_notices[&folder].len(),
                    1
                );
                lookup_fails.store(false, Ordering::Relaxed);
                world
                    .app
                    .show_extension_install_notices(&world.app.store().snapshot());
                world.pump();
            }
        }
        let state = world.app.store().snapshot();
        let toasts = &state.window(window.as_str()).unwrap().chrome.toasts;
        if enabled == Some(true) {
            assert_eq!(toasts.len(), 1);
            assert_eq!(toasts[0].message, "Work extension installed");
        } else {
            assert!(toasts.is_empty());
        }
        assert!(world.app.bridge.lock().extension_install_notices.is_empty());
    }

    #[test]
    fn extension_confirmation_waits_for_the_installing_profiles_window() {
        queued_extension_confirmation(Some(true), None);
    }

    #[test]
    fn queued_extension_confirmation_is_discarded_if_disabled_or_removed() {
        queued_extension_confirmation(Some(false), None);
        queued_extension_confirmation(None, None);
    }

    #[test]
    fn queued_extension_confirmation_survives_a_failed_lookup() {
        queued_extension_confirmation(Some(true), Some(false));
    }

    #[test]
    fn queued_extension_confirmation_retries_without_a_window_change() {
        queued_extension_confirmation(Some(true), Some(true));
    }

    fn extension_confirmation_with_held_list() -> (
        crate::tab_lifecycle::tests::World,
        WindowId,
        ardia_engine::ServiceEvent,
    ) {
        let world = crate::tab_lifecycle::tests::World::new(0);
        let profile = world
            .app
            .store()
            .dispatch(ardia_state::actions::Action::CreateProfile {
                name: "Work".into(),
                color: None,
                icon: None,
            })
            .unwrap()
            .profile
            .unwrap();
        let folder =
            crate::reconcile::canonical_profile_folder(&world.app.store().snapshot(), &profile);
        let id = "b".repeat(32);
        let installed = ardia_engine::ServiceEvent {
            topic: "extensionInstalled".into(),
            profile: Some(format!("/chromium/{folder}")),
            off_the_record: false,
            payload: json!({"id": id, "name": "Original extension"}),
        };
        world.app.extension_installed(&installed);
        world.engine.set_service_handler("ac_extensions_list", move |_, _| {
            Ok(json!({"extensions": [{"id": id, "name": "Original extension", "enabled": true}]}))
        });
        world.engine.gate().hold_services(&["ac_extensions_list"]);
        let window = world
            .app
            .store()
            .dispatch(ardia_state::actions::Action::OpenWindow {
                kind: ardia_state::windows::WindowKind::Main,
                profile: Some(profile),
                url: None,
                frame: None,
            })
            .unwrap()
            .window
            .unwrap();
        (world, window, installed)
    }

    #[test]
    fn queued_extension_confirmation_ignores_an_enabled_snapshot_after_invalidation() {
        let (world, window, installed) = extension_confirmation_with_held_list();
        world.pump();
        assert!(!world.engine.gate().held().is_empty());
        world.engine.emit(ardia_engine::EngineEvent::Service(
            ardia_engine::ServiceEvent {
                topic: "extensionInstallInvalidated".into(),
                profile: installed.profile,
                off_the_record: false,
                payload: json!({"id": installed.payload["id"]}),
            },
        ));
        world.engine.gate().stop_holding();
        assert_ne!(world.engine.gate().release_all(), 0);
        world.app.poll_parked();
        world.pump();
        assert!(
            world
                .app
                .store()
                .snapshot()
                .window(window.as_str())
                .unwrap()
                .chrome
                .toasts
                .is_empty()
        );
    }

    #[test]
    fn extension_update_preserves_queued_confirmation() {
        let (world, window, installed) = extension_confirmation_with_held_list();
        world.engine.emit(ardia_engine::EngineEvent::Service(
            ardia_engine::ServiceEvent {
                topic: "extensionInstallInvalidated".into(),
                profile: installed.profile,
                off_the_record: false,
                payload: json!({"id": installed.payload["id"], "reason": "update"}),
            },
        ));
        world.pump();
        world.engine.gate().stop_holding();
        world.engine.gate().release_all();
        world.app.poll_parked();
        world.pump();
        let state = world.app.store().snapshot();
        let toasts = &state.window(window.as_str()).unwrap().chrome.toasts;
        assert_eq!(toasts.len(), 1);
        assert_eq!(toasts[0].message, "Original extension installed");
    }

    #[test]
    fn extension_update_rechecks_an_in_flight_confirmation() {
        let (world, window, installed) = extension_confirmation_with_held_list();
        world.pump();
        assert!(!world.engine.gate().held().is_empty());
        let id = installed.payload["id"].clone();
        world.engine.set_service_handler("ac_extensions_list", move |_, _| {
            Ok(json!({"extensions": [{"id": installed.payload["id"], "name": "Original extension", "enabled": false}]}))
        });
        world.engine.emit(ardia_engine::EngineEvent::Service(
            ardia_engine::ServiceEvent {
                topic: "extensionInstallInvalidated".into(),
                profile: installed.profile,
                off_the_record: false,
                payload: json!({"id": id, "reason": "update"}),
            },
        ));
        assert_ne!(world.engine.gate().release_all(), 0);
        world.app.poll_parked();
        world.pump();
        let state = world.app.store().snapshot();
        assert!(
            state
                .window(window.as_str())
                .unwrap()
                .chrome
                .toasts
                .is_empty()
        );
        assert!(!world.engine.gate().held().is_empty());

        world.engine.gate().stop_holding();
        assert_ne!(world.engine.gate().release_all(), 0);
        world.app.poll_parked();
        world.pump();
        let state = world.app.store().snapshot();
        assert!(
            state
                .window(window.as_str())
                .unwrap()
                .chrome
                .toasts
                .is_empty()
        );
        assert!(world.app.bridge.lock().extension_install_notices.is_empty());
    }

    #[test]
    fn a_reinstall_supersedes_a_queued_or_in_flight_confirmation() {
        for in_flight in [false, true] {
            let (world, window, mut installed) = extension_confirmation_with_held_list();
            if in_flight {
                world.pump();
                assert!(!world.engine.gate().held().is_empty());
            }
            installed.payload["name"] = json!("Reinstalled extension");
            world.app.extension_installed(&installed);
            world.engine.gate().stop_holding();
            world.engine.gate().release_all();
            world.app.poll_parked();
            world.pump();
            let state = world.app.store().snapshot();
            let toasts = &state.window(window.as_str()).unwrap().chrome.toasts;
            assert_eq!(toasts.len(), 1);
            assert_eq!(toasts[0].message, "Reinstalled extension installed");
        }
    }

    #[test]
    fn extension_install_event_shows_a_toast_only_for_its_regular_profile() {
        let world = crate::tab_lifecycle::tests::World::new(0);
        let window = world.app.window_of(&world.front).unwrap();
        let state = world.app.store().snapshot();
        let profile = &state.window(window.as_str()).unwrap().profile_id;
        let folder = crate::reconcile::canonical_profile_folder(&state, profile);
        let profile_path = format!("/chromium/{folder}");
        let id = "a".repeat(32);
        let send = |profile: &str, id: &str, name: &str, private: bool| {
            let payload = json!({
                "profile": profile,
                "id": id,
                "name": name,
                "offTheRecord": private,
            });
            let event =
                ardia_engine::abi::decode_service_event("extensionInstalled", &payload.to_string());
            world
                .app
                .apply_counted_events(vec![crate::counted::Counted::new(event)]);
        };
        let toasts = || {
            world
                .app
                .store()
                .snapshot()
                .window(window.as_str())
                .unwrap()
                .chrome
                .toasts
                .clone()
        };
        assert!(toasts().is_empty());
        send("/chromium/Profile other", &id, "Other extension", false);
        send(&profile_path, &id, "Private extension", true);
        send(&profile_path, "../bad", "Malformed extension", false);
        send(&profile_path, &id, "\n\t", false);
        assert!(toasts().is_empty());

        send(&profile_path, &id, "  Sample\n Extension ", false);
        let toasts = toasts();
        assert_eq!(toasts.len(), 1);
        let toast = &toasts[0];
        assert_eq!(toast.message, "Sample Extension installed");
        assert_eq!(toast.kind, ardia_state::windows::ToastKind::Info);
        assert!(toast.expires_at.is_some());
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn the_menu_does_not_queue_work_for_an_unloaded_extension_list() {
        use ardia_state::ids::IdGen;
        use ardia_state::persistence::session::{LoadOptions, SessionData};

        let state = ardia_state::BrowserState::from_session(
            SessionData::fresh(LoadOptions::default()),
            1_795_000_000_000,
        );
        let store = Arc::new(ardia_state::BrowserStore::in_memory(
            state,
            IdGen::with_launch("menu-extension-list"),
        ));
        let engine = Arc::new(ardia_engine::MockBrowserEngine::started());
        let coordinator = AppCoordinator::new(store, engine, crate::CoordinatorConfig::default());
        coordinator.set_waker(|| {});
        coordinator.start();
        for _ in 0..12 {
            coordinator.poll_parked();
            if coordinator.pump().rounds == 0 && coordinator.poll_parked() == 0 {
                break;
            }
        }
        let state = coordinator.store.snapshot();
        assert!(crate::menu_bridge::focused_window(&state).is_some());
        coordinator.bridge.lock().extension_lists.clear();

        assert!(coordinator.menu_extensions(&state).is_empty());
        assert!(coordinator.bridge.lock().snapshots_pending.is_empty());
    }

    #[test]
    fn a_late_extension_reply_leaves_the_reopened_profiles_request_pending() {
        let mut bridge = crate::coordinator::Bridge::default();
        let profile = ProfileId::new("work");
        let old = bridge.begin_extension_load(&profile, false).unwrap();
        assert_eq!(bridge.advance_extension_load(&profile, &old), Some(false));

        bridge.forget_extension_load(&profile);
        let current = bridge.begin_extension_load(&profile, false).unwrap();
        assert_eq!(bridge.advance_extension_load(&profile, &old), None);
        assert!(!bridge.finish_extension_load(&profile, &old));
        assert_eq!(
            bridge.advance_extension_load(&profile, &current),
            Some(false)
        );
        assert!(!bridge.finish_extension_load(&profile, &old));
        assert!(bridge.finish_extension_load(&profile, &current));
    }

    #[test]
    fn new_tab_demand_coalesces_through_manifest_read_and_refresh_can_replace_it() {
        let mut bridge = crate::coordinator::Bridge::default();
        let profile = ProfileId::new("work");
        let first = bridge.begin_extension_load(&profile, false).unwrap();
        assert!(bridge.begin_extension_load(&profile, false).is_none());
        assert_eq!(bridge.advance_extension_load(&profile, &first), Some(false));
        assert!(bridge.begin_extension_load(&profile, false).is_none());

        let refresh = bridge.begin_extension_load(&profile, true).unwrap();
        assert!(!bridge.finish_extension_load(&profile, &first));
        assert!(bridge.begin_extension_load(&profile, false).is_none());
        assert_eq!(
            bridge.advance_extension_load(&profile, &refresh),
            Some(false)
        );
        assert!(bridge.finish_extension_load(&profile, &refresh));
        assert!(bridge.begin_extension_load(&profile, false).is_some());
    }

    #[test]
    fn registry_changes_during_the_list_request_skip_stale_manifest_reads() {
        let mut bridge = crate::coordinator::Bridge::default();
        let profile = ProfileId::new("work");
        let listed = bridge.begin_extension_load(&profile, false).unwrap();
        assert!(bridge.begin_extension_load(&profile, true).is_none());
        assert_eq!(bridge.advance_extension_load(&profile, &listed), Some(true));
        assert!(!bridge.finish_extension_load(&profile, &listed));
        assert!(bridge.begin_extension_load(&profile, true).is_some());
    }

    #[cfg(unix)]
    fn a_crx_beside(root: &std::path::Path) -> std::path::PathBuf {
        let dropped = root.join("blocker.crx");
        std::fs::write(&dropped, b"Cr24 checked").unwrap();
        dropped
    }

    #[test]
    #[cfg(unix)]
    fn a_staging_folder_that_is_a_link_or_open_to_others_is_refused() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(dir.path()).unwrap();
        let dropped = a_crx_beside(&root);
        let elsewhere = root.join("elsewhere");
        std::fs::create_dir(&elsewhere).unwrap();
        std::fs::set_permissions(&elsewhere, std::fs::Permissions::from_mode(0o700)).unwrap();
        let linked = root.join("linked");
        std::os::unix::fs::symlink(&elsewhere, &linked).unwrap();
        assert!(
            stage_dropped_crx(&dropped, &linked, MAX_DROPPED_CRX).is_err(),
            "a linked staging folder was used"
        );
        assert_eq!(std::fs::read_dir(&elsewhere).unwrap().count(), 0);

        let shared = root.join("shared");
        std::fs::create_dir(&shared).unwrap();
        std::fs::set_permissions(&shared, std::fs::Permissions::from_mode(0o770)).unwrap();
        assert!(
            stage_dropped_crx(&dropped, &shared, MAX_DROPPED_CRX).is_err(),
            "a group-writable staging folder was used"
        );
        assert_eq!(std::fs::read_dir(&shared).unwrap().count(), 0);

        let fresh = root.join("fresh");
        let staged = stage_dropped_crx(&dropped, &fresh, MAX_DROPPED_CRX).unwrap();
        assert_eq!(std::fs::read(&staged.file).unwrap(), b"Cr24 checked");
        assert_eq!(
            std::fs::metadata(&fresh).unwrap().permissions().mode() & 0o777,
            0o700
        );
    }

    #[test]
    #[cfg(unix)]
    fn a_staging_folder_owned_by_someone_else_is_refused() {
        let me = unsafe { libc::geteuid() };
        assert!(private_staging_folder(me, 0o40700, me).is_ok());
        assert!(private_staging_folder(me + 1, 0o40700, me).is_err());
        assert!(private_staging_folder(me, 0o40701, me).is_err());
        assert!(private_staging_folder(me, 0o40750, me).is_err());
        let dir = tempfile::tempdir().unwrap();
        let dropped = a_crx_beside(&std::fs::canonicalize(dir.path()).unwrap());
        let problem = stage_dropped_crx(&dropped, std::path::Path::new("/usr"), 64)
            .err()
            .expect("a root-owned folder was used");
        assert!(problem.to_string().contains("someone else"), "{problem}");
    }

    #[test]
    #[cfg(unix)]
    fn launch_reclaim_removes_only_folders_it_staged_and_leaves_the_rest() {
        let dir = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(dir.path()).unwrap();
        let dropped = a_crx_beside(&root);
        let staging = root.join(DROPPED_CRX_FOLDER);
        let live = stage_dropped_crx(&dropped, &staging, MAX_DROPPED_CRX).unwrap();
        let abandoned = stage_dropped_crx(&dropped, &staging, MAX_DROPPED_CRX).unwrap();
        let abandoned_folder = abandoned.folder.clone();
        std::mem::forget(abandoned);
        STAGED_THIS_RUN
            .lock()
            .remove(abandoned_folder.file_name().unwrap().to_str().unwrap());
        let outside = root.join("outside");
        std::fs::create_dir(&outside).unwrap();
        std::fs::write(outside.join("keep.txt"), b"keep").unwrap();
        let unknown_folder = staging.join("someone-elses");
        std::fs::create_dir(&unknown_folder).unwrap();
        std::fs::write(unknown_folder.join("extension.crx"), b"theirs").unwrap();
        let unmarked = staging.join(format!("{STAGING_PREFIX}{}", "0".repeat(32)));
        std::fs::create_dir(&unmarked).unwrap();
        std::fs::write(unmarked.join("extension.crx"), b"no marker").unwrap();
        let crowded = staging.join(format!("{STAGING_PREFIX}{}", "1".repeat(32)));
        std::fs::create_dir(&crowded).unwrap();
        std::fs::write(crowded.join(STAGING_MARKER), b"").unwrap();
        std::fs::write(crowded.join("notes.txt"), b"not ours").unwrap();
        let linked = staging.join(format!("{STAGING_PREFIX}{}", "2".repeat(32)));
        std::os::unix::fs::symlink(&outside, &linked).unwrap();
        std::fs::write(staging.join("loose.txt"), b"loose").unwrap();
        assert_eq!(reclaim_dropped_crx_staging(&staging).unwrap(), 1);
        assert!(
            !abandoned_folder.exists(),
            "the abandoned staged drop is reclaimed"
        );
        assert!(unknown_folder.join("extension.crx").exists());
        assert!(unmarked.join("extension.crx").exists());
        assert!(crowded.join("notes.txt").exists());
        assert!(std::fs::symlink_metadata(&linked).is_ok());
        assert!(staging.join("loose.txt").exists());
        assert_eq!(std::fs::read(outside.join("keep.txt")).unwrap(), b"keep");
        assert_eq!(
            std::fs::read(&live.file).unwrap(),
            b"Cr24 checked",
            "a drop staged in this run is kept"
        );
        let folder = live.folder.clone();
        drop(live);
        assert!(!folder.exists());
        assert_eq!(
            reclaim_dropped_crx_staging(&root.join("missing")).unwrap(),
            0
        );
        let linked_root = root.join("linked");
        std::os::unix::fs::symlink(&outside, &linked_root).unwrap();
        assert!(reclaim_dropped_crx_staging(&linked_root).is_err());
        assert!(outside.join("keep.txt").exists());
    }

    #[test]
    #[cfg(unix)]
    fn clean_up_never_unlinks_a_file_that_appeared_after_it_listed_the_folder() {
        let dir = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(dir.path()).unwrap();
        let staging = root.join(DROPPED_CRX_FOLDER);
        let staged = stage_dropped_crx(&a_crx_beside(&root), &staging, MAX_DROPPED_CRX).unwrap();
        let folder = staged.folder.clone();
        std::mem::forget(staged);
        STAGED_THIS_RUN
            .lock()
            .remove(folder.file_name().unwrap().to_str().unwrap());
        std::fs::remove_file(folder.join(STAGED_CRX_NAME)).unwrap();
        let late = folder.join(STAGED_CRX_NAME);
        let planted = late.clone();
        AFTER_STAGING_LISTED.with(|hook| {
            *hook.borrow_mut() = Some(Box::new(move || {
                std::fs::write(&planted, b"appeared later").unwrap();
            }));
        });
        let reclaimed = reclaim_dropped_crx_staging(&staging);
        AFTER_STAGING_LISTED.with(|hook| hook.borrow_mut().take());
        assert_eq!(reclaimed.unwrap(), 0, "a folder that changed isn't counted");
        assert_eq!(
            std::fs::read(&late).unwrap(),
            b"appeared later",
            "the late file is left alone"
        );
    }

    #[cfg(not(windows))]
    type SeenInstalls = Arc<parking_lot::Mutex<Vec<(String, Vec<u8>)>>>;

    #[cfg(not(windows))]
    fn dropping_app(
        root: &std::path::Path,
    ) -> (
        Arc<AppCoordinator>,
        Arc<ardia_engine::MockBrowserEngine>,
        SeenInstalls,
    ) {
        let store = Arc::new(ardia_state::BrowserStore::in_memory(
            ardia_state::BrowserState::from_session(
                ardia_state::persistence::session::SessionData::fresh(Default::default()),
                1_795_000_000_000,
            ),
            ardia_state::ids::IdGen::with_launch("crx-staging"),
        ));
        let engine = Arc::new(ardia_engine::MockBrowserEngine::started());
        let seen = SeenInstalls::default();
        let saw = seen.clone();
        engine.set_service_handler("ac_extensions_install_crx", move |_, args| {
            let path = args["path"].as_str().unwrap_or_default().to_owned();
            let bytes = std::fs::read(&path).unwrap_or_default();
            saw.lock().push((path, bytes));
            Ok(json!({"id": "abcdefghijklmnopabcdefghijklmnop"}))
        });
        let shared: Arc<dyn ardia_engine::BrowserEngine> = engine.clone();
        let app = AppCoordinator::new(
            store,
            shared,
            crate::CoordinatorConfig {
                data_dir: Some(root.to_path_buf()),
                ..crate::CoordinatorConfig::default()
            },
        );
        app.start();
        app.pump();
        (app, engine, seen)
    }

    #[cfg(not(windows))]
    fn installs(engine: &ardia_engine::MockBrowserEngine) -> usize {
        engine
            .calls()
            .into_iter()
            .filter(|call| {
                matches!(
                    call,
                    ardia_engine::mock::MockCall::Service { name, .. }
                        if name == "ac_extensions_install_crx"
                )
            })
            .count()
    }

    #[cfg(not(windows))]
    fn pump_until(app: &AppCoordinator, done: impl Fn() -> bool) {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while !done() && std::time::Instant::now() < deadline {
            app.pump();
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        app.pump();
    }

    #[test]
    #[cfg(unix)]
    fn a_dropped_crx_is_staged_off_the_calling_thread_then_installed_from_the_staged_copy() {
        use std::os::unix::fs::DirBuilderExt;
        let dir = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(dir.path()).unwrap();
        let dropped = a_crx_beside(&root);
        let staging = root.join(DROPPED_CRX_FOLDER);
        std::fs::DirBuilder::new()
            .mode(0o700)
            .create(&staging)
            .unwrap();
        let abandoned = staging.join(format!("{STAGING_PREFIX}{}", "a".repeat(32)));
        std::fs::create_dir(&abandoned).unwrap();
        std::fs::write(abandoned.join(STAGING_MARKER), b"").unwrap();
        std::fs::write(abandoned.join("extension.crx"), b"left").unwrap();
        let (app, engine, seen) = dropping_app(&root);
        pump_until(&app, || !abandoned.exists());
        assert!(
            !abandoned.exists(),
            "a launch reclaims what a quit left staged"
        );
        let window = app.focused_window().expect("a window");
        app.install_dropped_crx(&window, dropped.to_str().unwrap());
        assert_eq!(
            installs(&engine),
            0,
            "the copy runs on a worker, so nothing is installed before the caller returns"
        );
        pump_until(&app, || installs(&engine) > 0);
        let seen = seen.lock().clone();
        assert_eq!(seen.len(), 1);
        assert!(std::path::Path::new(&seen[0].0).starts_with(&staging));
        assert_eq!(seen[0].1, b"Cr24 checked");
        assert_eq!(
            std::fs::read_dir(&staging).unwrap().count(),
            0,
            "the staged copy goes once the install replies"
        );
    }

    #[test]
    #[cfg(unix)]
    fn repeated_crx_drops_share_staging_slots() {
        let dir = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(dir.path()).unwrap();
        let dropped = a_crx_beside(&root);
        let (app, engine, _) = dropping_app(&root);
        let window = app.focused_window().unwrap();
        let path = dropped.to_str().unwrap();

        for _ in 0..5 {
            app.install_dropped_crx(&window, path);
        }
        let state = app.store().snapshot();
        let toasts = &state.window(window.as_str()).unwrap().chrome.toasts;
        assert!(
            toasts
                .iter()
                .any(|toast| toast.message.contains("Too many extension installs"))
        );

        let staging = root.join(DROPPED_CRX_FOLDER);
        let finished = |total| {
            installs(&engine) >= total
                && std::fs::read_dir(&staging).is_ok_and(|mut files| files.next().is_none())
        };
        pump_until(&app, || finished(4));
        assert!(finished(4));
        assert_eq!(installs(&engine), 4);

        app.install_dropped_crx(&window, path);
        pump_until(&app, || finished(5));
        assert!(finished(5));
        assert_eq!(installs(&engine), 5);
    }

    #[test]
    #[cfg(unix)]
    fn a_crx_dropped_on_a_page_is_staged_like_one_dropped_on_the_window() {
        let dir = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(dir.path()).unwrap();
        let dropped = a_crx_beside(&root);
        let page = root.join("page.html");
        std::fs::write(&page, b"<p>").unwrap();
        let (app, engine, seen) = dropping_app(&root);
        let window = app.focused_window().unwrap();
        let previous_profile = app
            .store()
            .snapshot()
            .window(window.as_str())
            .unwrap()
            .profile_id
            .clone();
        let profile = app
            .dispatch_action(ardia_state::Action::CreateProfile {
                name: "Work".into(),
                color: None,
                icon: None,
            })
            .unwrap()
            .profile
            .unwrap();
        let state_tab = app
            .dispatch_action(ardia_state::Action::NewTab {
                window: window.clone(),
                tab: ardia_state::NewTab {
                    profile: Some(profile.clone()),
                    url: Some("https://example.test/".into()),
                    ..Default::default()
                },
            })
            .unwrap()
            .tab
            .unwrap();
        pump_until(&app, || app.engine_tab(&state_tab).is_some());
        let tab = app.engine_tab(&state_tab).unwrap();
        app.dispatch_action(ardia_state::Action::SwitchProfile {
            window: window.clone(),
            profile: previous_profile,
        })
        .unwrap();
        app.pump();
        assert_ne!(
            app.store()
                .snapshot()
                .window(window.as_str())
                .unwrap()
                .profile_id,
            profile
        );
        let path = |file: &std::path::Path| file.to_string_lossy().into_owned();
        engine.emit(ardia_engine::EngineEvent::ExtensionFilesDropped {
            tab: None,
            paths: vec![path(&dropped)],
        });
        engine.emit(ardia_engine::EngineEvent::ExtensionFilesDropped {
            tab: Some(tab),
            paths: vec![path(&dropped), path(&page)],
        });
        app.pump();
        engine.emit(ardia_engine::EngineEvent::ExtensionFilesDropped {
            tab: Some(tab),
            paths: vec![path(&dropped)],
        });
        pump_until(&app, || installs(&engine) > 0);
        let install_profile = app.service_profile_dir(&profile).unwrap();
        assert!(engine.calls().iter().any(|call| {
            matches!(
                call,
                ardia_engine::mock::MockCall::Service { name, profile_dir, args }
                    if name == "ac_extensions_install_crx" && profile_dir == &install_profile
                        && args["tabId"] == engine.tab_info(tab).unwrap().tab_id
            )
        }));
        let seen = seen.lock().clone();
        assert_eq!(
            seen.len(),
            1,
            "a drop with a file that isn't a .crx installs nothing"
        );
        let staging = root.join(DROPPED_CRX_FOLDER);
        assert!(
            std::path::Path::new(&seen[0].0).starts_with(&staging),
            "{} wasn't staged",
            seen[0].0
        );
        assert_eq!(seen[0].1, b"Cr24 checked");
        assert_eq!(std::fs::read_dir(&staging).unwrap().count(), 0);
    }

    #[test]
    #[cfg(unix)]
    fn a_dropped_crx_is_copied_from_the_file_that_was_checked_into_a_private_folder() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(dir.path()).unwrap();
        let dropped = root.join("blocker.crx");
        std::fs::write(&dropped, b"Cr24 checked").unwrap();
        let staging = root.join("staging");
        let staged = stage_dropped_crx(&dropped, &staging, MAX_DROPPED_CRX).unwrap();
        std::fs::write(&dropped, b"swapped after the check").unwrap();
        assert_eq!(std::fs::read(&staged.file).unwrap(), b"Cr24 checked");
        let mode =
            |path: &std::path::Path| std::fs::metadata(path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&staged.folder), 0o700);
        assert_eq!(mode(&staged.file), 0o600);
        let folder = staged.folder.clone();
        drop(staged);
        assert!(
            !folder.exists(),
            "the staged copy goes once the install is done"
        );

        let fifo = root.join("pipe.crx");
        let name = std::ffi::CString::new(fifo.to_str().unwrap()).unwrap();
        assert_eq!(unsafe { libc::mkfifo(name.as_ptr(), 0o600) }, 0);
        let (done, finished) = std::sync::mpsc::channel();
        let (fifo_path, fifo_staging) = (fifo, staging.clone());
        std::thread::spawn(move || {
            let _ =
                done.send(stage_dropped_crx(&fifo_path, &fifo_staging, MAX_DROPPED_CRX).is_err());
        });
        assert_eq!(
            finished.recv_timeout(std::time::Duration::from_secs(5)),
            Ok(true),
            "a FIFO is refused at once"
        );
        std::fs::create_dir(root.join("folder.crx")).unwrap();
        let big = std::fs::File::create(root.join("big.crx")).unwrap();
        big.set_len(65).unwrap();
        std::fs::write(root.join("page.html"), b"<p>").unwrap();
        for refused in [
            root.join("folder.crx"),
            root.join("big.crx"),
            root.join("missing.crx"),
            root.join("page.html"),
            std::path::PathBuf::from("relative.crx"),
        ] {
            assert!(
                stage_dropped_crx(&refused, &staging, 64).is_err(),
                "{refused:?} was staged"
            );
        }
        assert_eq!(
            std::fs::read_dir(&staging).unwrap().count(),
            0,
            "a refused drop leaves nothing staged"
        );
    }

    #[test]
    fn a_launch_reports_drops_since_the_last_one_in_its_consent_period_and_what_was_on_then() {
        let dir = tempfile::tempdir().expect("dir");
        let period = ardia_telemetry::Consent::from_epoch("load-health-a");
        let first = json!({"dropped": 3, "enabled": 0});
        let mut book = LoadHealthBook::at(dir.path());
        assert_eq!(
            book.exchange("", &first, period.as_ref(), true),
            LoadChange {
                dropped_new: 0,
                enabled_last_launch: -1
            }
        );
        let mut next_launch = LoadHealthBook::at(dir.path());
        assert_eq!(
            next_launch.exchange(
                "",
                &json!({"dropped": 3, "enabled": 2}),
                period.as_ref(),
                true
            ),
            LoadChange {
                dropped_new: 0,
                enabled_last_launch: 0
            }
        );
        let mut moved = LoadHealthBook::at(dir.path());
        assert_eq!(
            moved.exchange(
                "",
                &json!({"dropped": 7, "enabled": 0}),
                period.as_ref(),
                true
            ),
            LoadChange {
                dropped_new: 4,
                enabled_last_launch: 2
            }
        );
        assert_eq!(
            moved.exchange(
                "other",
                &json!({"dropped": 1, "enabled": 1}),
                period.as_ref(),
                true
            ),
            LoadChange::default()
        );
        let saved: Value = serde_json::from_str(
            &std::fs::read_to_string(dir.path().join(LOAD_HEALTH_DOC)).expect("saved"),
        )
        .expect("json");
        assert_eq!(saved["version"], 2);
        assert_eq!(saved["consent"], "load-health-a");
        assert_eq!(saved["profiles"][""], json!({"dropped": 7, "enabled": 0}));
    }

    #[test]
    fn the_baseline_never_crosses_a_consent_period() {
        let dir = tempfile::tempdir().expect("dir");
        let shared = ardia_telemetry::Consent::from_epoch("load-health-b");
        let later = ardia_telemetry::Consent::from_epoch("load-health-c");
        LoadHealthBook::at(dir.path()).exchange(
            "",
            &json!({"dropped": 2, "enabled": 5}),
            shared.as_ref(),
            true,
        );
        assert_eq!(
            LoadHealthBook::at(dir.path()).exchange(
                "",
                &json!({"dropped": 9, "enabled": 0}),
                None,
                false
            ),
            LoadChange::default()
        );
        assert_eq!(
            LoadHealthBook::at(dir.path()).last_load("", shared.as_ref(), true),
            Some(LastLoad {
                dropped: 2,
                enabled: 5
            }),
            "a launch with sharing off leaves the shared baseline alone"
        );
        assert_eq!(
            LoadHealthBook::at(dir.path()).last_load("", shared.as_ref(), false),
            None,
            "a load whose period ended before it answered reads no baseline"
        );
        assert_eq!(
            LoadHealthBook::at(dir.path()).exchange(
                "",
                &json!({"dropped": 9, "enabled": 0}),
                later.as_ref(),
                true
            ),
            LoadChange::default()
        );
        assert_eq!(
            LoadHealthBook::at(dir.path()).last_load("", shared.as_ref(), true),
            None
        );
    }

    #[test]
    fn saved_baselines_parse_only_in_their_own_versions_and_shapes() {
        assert_eq!(parse_last_loads(None), LastLoads::default());
        assert_eq!(parse_last_loads(Some("not json")), LastLoads::default());
        let v1 =
            r#"{"version": 1, "profiles": {"": {"dropped": 1, "enabled": 1}}, "consent": "x"}"#;
        assert_eq!(parse_last_loads(Some(v1)), LastLoads::default());
        let newer = r#"{"version": 3, "consent": "x", "profiles": {}}"#;
        assert_eq!(parse_last_loads(Some(newer)), LastLoads::default());
        let v2 = r#"{"version": 2, "consent": "x", "profiles": {"": {"dropped": 1, "enabled": 4}, "bad": {"dropped": -1, "enabled": 1}, "half": {"dropped": 1.5, "enabled": 1}}}"#;
        let parsed = parse_last_loads(Some(v2));
        assert_eq!(parsed.consent.as_deref(), Some("x"));
        assert_eq!(
            parsed.loads.into_iter().collect::<Vec<_>>(),
            vec![(
                "".to_owned(),
                LastLoad {
                    dropped: 1,
                    enabled: 4
                }
            )]
        );
    }

    #[test]
    fn lists_parse_leniently_and_keep_private_windows_to_allowed_extensions() {
        let reply = json!({"extensions": [
            {"id": "a", "name": "Alpha", "enabled": true, "pinned": true, "pinnedIndex": 2, "incognito": true,
             "icon": "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg=="},
            {"id": "b", "enabled": false, "pinned": "yes"},
            {"name": "no id"},
            "garbage"
        ]});
        let all = parse_list(&reply, false);
        assert_eq!(all.len(), 2);
        assert_eq!(all[0].name, "Alpha");
        assert_eq!(all[0].pinned_index, Some(2));
        assert!(all[0].icon.is_some());
        assert_eq!(all[1].name, "b");
        assert!(!all[1].pinned);
        assert_eq!(parse_list(&reply, true).len(), 1);
        assert!(parse_list(&json!("nonsense"), false).is_empty());
    }

    #[test]
    fn action_states_add_badges_titles_and_popups() {
        let items = vec![ExtensionItem {
            id: "a".into(),
            name: "Alpha".into(),
            ..ExtensionItem::default()
        }];
        let mut states = ExtensionActionStates::new();
        states.insert(
            "a".into(),
            ardia_engine::ExtensionActionState {
                title: "Alpha on this page".into(),
                badge_text: "12345".into(),
                popup: Some(json!("chrome-extension://a/popup.html")),
                ..Default::default()
            },
        );
        let merged = with_action_states(&items, &states);
        assert_eq!(merged[0].badge, "1234");
        assert_eq!(merged[0].tooltip(), "Alpha on this page");
        assert_eq!(
            popup_url(&states, "a").as_deref(),
            Some("chrome-extension://a/popup.html")
        );
        states.get_mut("a").unwrap().popup = Some(json!("javascript:alert(1)"));
        assert_eq!(popup_url(&states, "a"), None);
    }

    #[test]
    fn rapid_extension_action_bursts_coalesce_instead_of_refreshing_each_event() {
        let started = crate::telemetry::test_client::start_isolated(true);
        let consent = ardia_telemetry::consent_now();
        let store = Arc::new(ardia_state::BrowserStore::in_memory(
            ardia_state::BrowserState::from_session(
                ardia_state::persistence::session::SessionData::fresh(Default::default()),
                1_795_000_000_000,
            ),
            ardia_state::ids::IdGen::with_launch("ext-coalesce"),
        ));
        let shared: Arc<dyn ardia_engine::BrowserEngine> =
            Arc::new(ardia_engine::MockBrowserEngine::started());
        let app = AppCoordinator::new(store, shared, crate::CoordinatorConfig::default());
        app.start();
        app.pump();
        let window = app.focused_window().expect("a window");
        app.bridge
            .lock()
            .toolbar_snapshots
            .insert(window, (None, ExtensionList::default()));
        ardia_telemetry::counts::take(consent.as_ref());
        let t0 = std::time::Instant::now();
        for offset in 0..20 {
            app.extension_actions_changed_at(t0 + std::time::Duration::from_millis(offset));
        }
        let immediate = ardia_telemetry::counts::take(consent.as_ref())
            .get("extension_action_refreshes")
            .and_then(serde_json::Value::as_u64)
            .unwrap_or(0);
        assert_eq!(immediate, 1);
        let current_gen = app
            .bridge
            .lock()
            .action_refresh
            .scheduled_generation()
            .expect("coalesced burst should schedule a trailing refresh");
        app.flush_extension_actions_changed(current_gen.wrapping_sub(1));
        assert_eq!(
            app.bridge.lock().action_refresh.scheduled_generation(),
            Some(current_gen),
            "a stale timer callback must not consume a newer burst"
        );
        app.flush_extension_actions_changed(current_gen);
        let trailing = ardia_telemetry::counts::take(consent.as_ref())
            .get("extension_action_refreshes")
            .and_then(serde_json::Value::as_u64)
            .unwrap_or(0);
        assert_eq!(trailing, 1);
        drop(started);
    }
}

#[cfg(all(test, windows))]
#[test]
fn desktop_folder_stages_only_a_bounded_regular_crx_and_reclaims_it() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("staging");
    let source = tmp.path().join("input.crx");
    std::fs::write(&source, b"extension").unwrap();
    assert!(stage_dropped_crx(&source, &root, 2).is_err());
    assert!(stage_dropped_crx(std::path::Path::new("input.crx"), &root, 32).is_err());
    let staged = stage_dropped_crx(&source, &root, 32).unwrap();
    assert_eq!(std::fs::read(&staged.file).unwrap(), b"extension");
    assert_eq!(reclaim_dropped_crx_staging(&root).unwrap(), 0);
    let folder = staged.folder.clone();
    drop(staged);
    assert!(!folder.exists());
}
