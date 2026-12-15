use std::collections::{HashMap, VecDeque};
use std::sync::Arc;
use std::time::{Duration, Instant};

use ardia_engine::{BrowsingDataKind, Services};
use ardia_state::actions::Action;
use ardia_state::downloads::{Download, DownloadState, FileIdentity, TrashRequest};
use ardia_state::{ProfileId, WindowId};
use ardia_ui::{ClearBrowsingData, Confirmation, NativeMenuItem};
use futures::channel::oneshot;

use crate::coordinator::AppCoordinator;
use crate::counted::Counted;

fn open_without_following(path: &str) -> Option<std::fs::File> {
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    options.open(path).ok()
}

fn trash_the_downloaded_file(
    store: &ardia_state::BrowserStore,
    request: &TrashRequest,
    move_to_trash: crate::native_ui::MoveToTrash,
) -> bool {
    let state = store.snapshot();
    let current = state.downloads.get(request.download.id.as_str());
    let Some(downloaded) = current.and_then(|row| row.file) else {
        return trash_by_path(request, current, move_to_trash);
    };
    let opened = open_without_following(request.path());
    let on_disk = opened.as_ref().and_then(FileIdentity::of_file);
    let still_there = || {
        FileIdentity::without_following(request.path())
            .is_some_and(|entry| entry.same_file(&downloaded))
    };
    if !request.may_move(current, Some(downloaded), on_disk) || !still_there() {
        ardia_telemetry::counts::count("download_trash_skipped_changed");
        return false;
    }
    let trashed = move_to_trash(request.path());
    drop(opened);
    let crate::native_ui::Trashed::Moved { landed } = trashed else {
        return false;
    };
    let Some(landed) = landed else {
        ardia_telemetry::counts::count(TRASH_LANDING_UNKNOWN);
        return true;
    };
    let Some(seen) = identity_without_following(&landed) else {
        ardia_telemetry::counts::count(TRASH_LANDING_UNKNOWN);
        return false;
    };
    if seen.same_file(&downloaded) {
        return true;
    }
    ardia_telemetry::counts::count(TRASH_SWAP_SEEN);
    if put_back(&landed, seen, request.path()) {
        log::warn!(
            "another file took the download's place as it moved to the Trash, so it was put back"
        );
    } else {
        ardia_telemetry::counts::count(TRASH_PUT_BACK_FAILED);
        log::warn!(
            "another file took the download's place as it moved to the Trash and couldn't be put back"
        );
    }
    false
}

pub const TRASH_SWAP_SEEN: &str = "download_trash_swap_seen";
pub const TRASH_PUT_BACK_FAILED: &str = "download_trash_put_back_failed";
pub const TRASH_LANDING_UNKNOWN: &str = "download_trash_landing_unknown";

fn downloaded_file(shown: Option<&Download>, download: &Download) -> Option<FileIdentity> {
    if download.state != DownloadState::Finished {
        return None;
    }
    match shown {
        Some(row) if row.state == DownloadState::Finished && row.path == download.path => row.file,
        Some(_) => FileIdentity::without_following(&download.path),
        None => None,
    }
}

fn identity_without_following(path: &std::path::Path) -> Option<FileIdentity> {
    if path.as_os_str().is_empty() {
        return None;
    }
    #[cfg(unix)]
    {
        std::fs::symlink_metadata(path)
            .ok()
            .map(|found| FileIdentity::from_metadata(&found))
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt as _;
        const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
        const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
        let file = std::fs::OpenOptions::new()
            .access_mode(0)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
            .open(path)
            .ok()?;
        FileIdentity::of_file(&file)
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = path;
        None
    }
}

pub(crate) fn put_back(landed: impl AsRef<std::path::Path>, seen: FileIdentity, to: &str) -> bool {
    let landed = landed.as_ref();
    let Some(folder) = landed.parent() else {
        return false;
    };
    let mut tag = uuid::Uuid::new_v4().simple().to_string();
    tag.truncate(12);
    let held = folder.join(format!("Ardia put back {tag}"));
    if !exclusive_rename_path(landed, &held) {
        return false;
    }
    let still_seen = identity_without_following(&held).is_some_and(|entry| entry.same_file(&seen));
    if still_seen && exclusive_rename_path(&held, std::path::Path::new(to)) {
        return true;
    }
    if !exclusive_rename_path(&held, landed) {
        log::warn!(
            "an item Ardia tried to put back stays in the Trash as \"Ardia put back {tag}\", because its old name there was taken"
        );
    }
    false
}

#[cfg(unix)]
pub(crate) fn exclusive_rename_path(
    from: impl AsRef<std::path::Path>,
    to: impl AsRef<std::path::Path>,
) -> bool {
    use std::os::unix::ffi::OsStrExt;
    let c_path = |path: &std::path::Path| std::ffi::CString::new(path.as_os_str().as_bytes());
    let (Ok(c_from), Ok(c_to)) = (c_path(from.as_ref()), c_path(to.as_ref())) else {
        return false;
    };
    exclusive_rename(&c_from, &c_to)
}

#[cfg(windows)]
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

#[cfg(not(any(unix, windows)))]
pub(crate) fn exclusive_rename_path(
    _: impl AsRef<std::path::Path>,
    _: impl AsRef<std::path::Path>,
) -> bool {
    false
}

#[cfg(target_os = "macos")]
fn exclusive_rename(from: &std::ffi::CStr, to: &std::ffi::CStr) -> bool {
    unsafe { libc::renamex_np(from.as_ptr(), to.as_ptr(), libc::RENAME_EXCL) == 0 }
}

#[cfg(target_os = "linux")]
fn exclusive_rename(from: &std::ffi::CStr, to: &std::ffi::CStr) -> bool {
    unsafe {
        libc::renameat2(
            libc::AT_FDCWD,
            from.as_ptr(),
            libc::AT_FDCWD,
            to.as_ptr(),
            libc::RENAME_NOREPLACE,
        ) == 0
    }
}

#[cfg(all(unix, not(any(target_os = "macos", target_os = "linux"))))]
fn exclusive_rename(_: &std::ffi::CStr, _: &std::ffi::CStr) -> bool {
    false
}

fn regular_file_identity(path: &std::path::Path) -> Option<FileIdentity> {
    if path.as_os_str().is_empty() {
        return None;
    }
    #[cfg(unix)]
    {
        let meta = std::fs::symlink_metadata(path).ok()?;
        meta.is_file().then(|| FileIdentity::from_metadata(&meta))
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt as _;
        const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
        const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
        let file = std::fs::OpenOptions::new()
            .access_mode(0)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
            .open(path)
            .ok()?;
        let meta = file.metadata().ok()?;
        if !meta.is_file() || meta.file_type().is_symlink() {
            return None;
        }
        FileIdentity::of_file(&file)
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = path;
        None
    }
}

fn trash_by_path(
    request: &TrashRequest,
    current: Option<&ardia_state::downloads::Download>,
    move_to_trash: crate::native_ui::MoveToTrash,
) -> bool {
    let before = regular_file_identity(std::path::Path::new(request.path()));
    let Some(before) = before.filter(|_| request.still_names(current)) else {
        ardia_telemetry::counts::count("download_trash_skipped_changed");
        return false;
    };
    ardia_telemetry::counts::count("download_trash_unrecorded_by_path");
    match move_to_trash(request.path()) {
        crate::native_ui::Trashed::NotMoved => false,
        crate::native_ui::Trashed::Moved { landed: None } => {
            ardia_telemetry::counts::count(TRASH_LANDING_UNKNOWN);
            false
        }
        crate::native_ui::Trashed::Moved {
            landed: Some(landed),
        } => {
            let Some(seen) = identity_without_following(&landed) else {
                ardia_telemetry::counts::count(TRASH_LANDING_UNKNOWN);
                return false;
            };
            if seen.same_file(&before) {
                return true;
            }
            ardia_telemetry::counts::count(TRASH_SWAP_SEEN);
            if put_back(&landed, seen, request.path()) {
                log::warn!(
                    "another file took the download's place as it moved to the Trash, so it was put back"
                );
            } else {
                ardia_telemetry::counts::count(TRASH_PUT_BACK_FAILED);
                log::warn!(
                    "another file took the download's place as it moved to the Trash and couldn't be put back"
                );
            }
            false
        }
    }
}

const ARCHIVE_ENDINGS: [&str; 13] = [
    ".zip", ".tar", ".tgz", ".tbz", ".tbz2", ".txz", ".cpio", ".tar.gz", ".tar.bz2", ".tar.xz",
    ".gz", ".bz2", ".xz",
];

pub fn is_archive(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    ARCHIVE_ENDINGS.iter().any(|ending| lower.ends_with(ending))
}

pub fn open_download_with<Opening, Open, Reveal>(
    path: &str,
    open: Open,
    reveal: Reveal,
) -> impl std::future::Future<Output = bool> + use<Opening, Open, Reveal>
where
    Opening: std::future::Future<Output = bool>,
    Open: FnOnce(&str) -> Opening,
    Reveal: FnOnce(&str),
{
    let archive = is_archive(path).then(|| (path.to_owned(), crate::counted::token()));
    let opening = open(path);
    async move {
        if !opening.await {
            return false;
        }
        if let Some((path, consent)) = archive {
            ardia_telemetry::counts::add_for(consent.as_ref(), "download_archives_opened", 1);
            reveal(&path);
        }
        true
    }
}

pub fn browsing_data_kinds(request: &ClearBrowsingData) -> Vec<BrowsingDataKind> {
    let mut kinds = Vec::new();
    if request.history {
        kinds.push(BrowsingDataKind::History);
    }
    if request.site_data {
        kinds.push(BrowsingDataKind::SiteData);
        kinds.push(BrowsingDataKind::Cache);
    }
    kinds
}

pub const MAX_FILE_ICONS: usize = 256;
pub const MAX_WAITING_FILE_ICONS: usize = 32;
pub const FILE_ICON_RETRY: Duration = Duration::from_secs(10);

pub(crate) type DrawFileIcon = fn(&str, f64) -> Option<Vec<u8>>;

enum FileIconEntry {
    Waiting(u64),
    Drawn(Arc<gpui::Image>),
    Failed(Instant),
}

pub(crate) struct FileIconJob {
    key: String,
    path: String,
    points: f32,
    request: u64,
    draw: DrawFileIcon,
}

struct FileIconAsk {
    start_drawing: bool,
    dropped: u64,
}

#[derive(Default)]
pub struct FileIcons {
    entries: HashMap<String, FileIconEntry>,
    waiting: VecDeque<crate::counted::Counted<FileIconJob>>,
    drawing: bool,
    requests: u64,
}

enum IconLookup {
    Miss,
    Hit(Option<Arc<gpui::Image>>),
}

impl FileIcons {
    fn look(&self, key: &str, now: Instant) -> IconLookup {
        match self.entries.get(key) {
            Some(FileIconEntry::Drawn(icon)) => IconLookup::Hit(Some(Arc::clone(icon))),
            Some(FileIconEntry::Waiting(_)) => IconLookup::Hit(None),
            Some(FileIconEntry::Failed(at))
                if now.saturating_duration_since(*at) < FILE_ICON_RETRY =>
            {
                IconLookup::Hit(None)
            }
            Some(FileIconEntry::Failed(_)) | None => IconLookup::Miss,
        }
    }

    fn queue(&mut self, mut job: FileIconJob) -> FileIconAsk {
        if self.entries.len() >= MAX_FILE_ICONS {
            self.entries.clear();
            self.waiting.clear();
        }
        self.requests += 1;
        job.request = self.requests;
        self.entries
            .insert(job.key.clone(), FileIconEntry::Waiting(job.request));
        self.waiting.push_back(Counted::new(job));
        let mut dropped = 0;
        while self.waiting.len() > MAX_WAITING_FILE_ICONS {
            if let Some(old) = self.waiting.pop_front() {
                let old = old.into_inner();
                self.forget_waiting(&old.key, old.request);
                dropped += 1;
            }
        }
        let start_drawing = !self.drawing;
        self.drawing = true;
        FileIconAsk {
            start_drawing,
            dropped,
        }
    }

    fn waits_for(&self, key: &str, request: u64) -> bool {
        matches!(self.entries.get(key), Some(FileIconEntry::Waiting(waiting)) if *waiting == request)
    }

    fn forget_waiting(&mut self, key: &str, request: u64) {
        if self.waits_for(key, request) {
            self.entries.remove(key);
        }
    }

    fn next(&mut self) -> Option<Counted<FileIconJob>> {
        let job = self.waiting.pop_front();
        if job.is_none() {
            self.drawing = false;
        }
        job
    }

    fn stop_drawing(&mut self) {
        for job in std::mem::take(&mut self.waiting) {
            let job = job.into_inner();
            self.forget_waiting(&job.key, job.request);
        }
        self.drawing = false;
    }

    fn drawn(
        &mut self,
        key: String,
        request: u64,
        icon: Option<Arc<gpui::Image>>,
        now: Instant,
    ) -> bool {
        if !self.waits_for(&key, request) {
            return false;
        }
        match icon {
            Some(icon) => {
                self.entries.insert(key, FileIconEntry::Drawn(icon));
                true
            }
            None => {
                self.entries.insert(key, FileIconEntry::Failed(now));
                false
            }
        }
    }
}

impl AppCoordinator {
    pub fn native_menu(&self, items: Vec<NativeMenuItem>) -> oneshot::Receiver<Option<String>> {
        let (answer, reply) = oneshot::channel();
        let test = std::env::var(crate::control_peer::TEST_ENV).ok();
        let test_file = crate::menu_test::test_file(
            self.config.scratch,
            self.config.data_dir.as_deref(),
            test.as_deref(),
        );
        if let Some(file) = test_file {
            let _ = answer.send(crate::menu_test::answer(&items, &file));
            return reply;
        }
        if self.config.background {
            log::info!(
                "pop-up menu (not shown): {}",
                crate::menu_test::describe(&items)
            );
        }
        self.spawn_under(crate::counted::token(), async move {
            crate::native_ui::popup_menu(
                &items,
                Box::new(move |chosen| {
                    let _ = answer.send(chosen);
                }),
            );
        });
        reply
    }

    pub fn cached_file_icon(&self, path: &str, points: f32) -> Option<Arc<gpui::Image>> {
        self.file_icon_drawn_by(
            path,
            points,
            crate::native_ui::file_icon_png,
            Instant::now(),
        )
    }

    pub(crate) fn file_icon_drawn_by(
        &self,
        path: &str,
        points: f32,
        draw: DrawFileIcon,
        now: Instant,
    ) -> Option<Arc<gpui::Image>> {
        let key = format!("{path}@{points}");
        let asked = {
            let mut bridge = self.bridge.lock();
            if let IconLookup::Hit(found) = bridge.file_icons.look(&key, now) {
                return found;
            }
            bridge.file_icons.queue(FileIconJob {
                key,
                path: path.to_owned(),
                points,
                request: 0,
                draw,
            })
        };
        if asked.dropped > 0 {
            ardia_telemetry::counts::add("file_icons_dropped_waiting", asked.dropped);
        }
        if asked.start_drawing {
            self.start_drawing_file_icons();
        }
        None
    }

    fn start_drawing_file_icons(&self) {
        let me = self.weak();
        let started =
            crate::counted::thread_under("ardia-file-icon", crate::counted::token(), move || {
                loop {
                    let next = match me.upgrade() {
                        Some(coordinator) => coordinator.bridge.lock().file_icons.next(),
                        None => return,
                    };
                    let Some(job) = next else {
                        return;
                    };
                    let drawn = job.run(|job| {
                        let png = (job.draw)(&job.path, f64::from(job.points));
                        let Some(coordinator) = me.upgrade() else {
                            return false;
                        };
                        let FileIconJob { key, request, .. } = job;
                        coordinator.post(move |c| c.file_icon_drawn(key, request, png));
                        true
                    });
                    if !drawn {
                        return;
                    }
                }
            });
        if let Err(problem) = started {
            log::debug!("file icons couldn't be drawn: {problem}");
            self.bridge.lock().file_icons.stop_drawing();
        }
    }

    fn file_icon_drawn(&self, key: String, request: u64, png: Option<Vec<u8>>) {
        let icon = png.map(|png| Arc::new(gpui::Image::from_bytes(gpui::ImageFormat::Png, png)));
        let shown = self
            .bridge
            .lock()
            .file_icons
            .drawn(key, request, icon, Instant::now());
        if shown {
            self.signal
                .emit(ardia_ui::host_data::HostTopics::FILE_ICONS);
        }
    }

    #[cfg(test)]
    pub(crate) fn file_icons_waiting(&self) -> usize {
        self.bridge.lock().file_icons.waiting.len()
    }

    #[cfg(test)]
    pub(crate) fn file_icon_kept(&self, path: &str, points: f32) -> Option<bool> {
        match self
            .bridge
            .lock()
            .file_icons
            .entries
            .get(&format!("{path}@{points}"))?
        {
            FileIconEntry::Drawn(_) => Some(true),
            FileIconEntry::Waiting(_) | FileIconEntry::Failed(_) => Some(false),
        }
    }

    pub fn open_file_path(&self, path: &str) -> bool {
        self.open_file_path_or(path, |_| log::warn!("a file didn't open"))
    }

    pub(crate) fn open_file_path_or(
        &self,
        path: &str,
        failed: impl FnOnce(&AppCoordinator) + 'static,
    ) -> bool {
        let mut opening = crate::native_ui::open_file_path(path);
        if let Some(opened) = futures::FutureExt::now_or_never(&mut opening) {
            return opened;
        }
        let me = self.weak();
        self.spawn_under(crate::counted::token(), async move {
            if !opening.await
                && let Some(me) = me.upgrade()
            {
                failed(&me);
            }
        });
        true
    }

    pub fn open_download_file(&self, path: &str) -> oneshot::Receiver<bool> {
        let opening = open_download_with(path, crate::native_ui::open_file_path, |path| {
            crate::native_ui::reveal_path(path);
        });
        let (answer, reply) = oneshot::channel();
        self.spawn_under(crate::counted::token(), async move {
            let _ = answer.send(opening.await);
        });
        reply
    }

    pub fn trash_download(&self, request: TrashRequest) -> oneshot::Receiver<bool> {
        self.trash_download_with(request, crate::native_ui::move_to_trash)
    }

    pub(crate) fn trash_download_with(
        &self,
        request: TrashRequest,
        move_to_trash: crate::native_ui::MoveToTrash,
    ) -> oneshot::Receiver<bool> {
        let (answer, reply) = oneshot::channel();
        let store = Arc::clone(self.store());
        let moved =
            crate::counted::thread_under("ardia-trash", crate::counted::token(), move || {
                let _ = answer.send(trash_the_downloaded_file(&store, &request, move_to_trash));
            });
        if let Err(problem) = moved {
            log::warn!("a download couldn't be moved to the Trash: {problem}");
        }
        reply
    }

    pub(crate) fn note_downloaded_file(&self, shown: Option<&Download>, download: &mut Download) {
        download.file = downloaded_file(shown, download);
    }

    pub fn toggle_opening_when_done(&self, id: String) {
        let mut bridge = self.bridge.lock();
        if !bridge.open_when_done.remove(&id) {
            bridge.open_when_done.insert(id);
        }
    }

    pub fn opening_when_done(&self, id: &str) -> bool {
        self.bridge.lock().open_when_done.contains(id)
    }

    pub(crate) fn open_if_done(&self, download: &Download) {
        note_download_flow(download);
        if download.state == DownloadState::Downloading {
            return;
        }
        let wanted = self
            .bridge
            .lock()
            .open_when_done
            .remove(download.id.as_str());
        if wanted && download.state == DownloadState::Finished && !download.path.is_empty() {
            drop(self.open_download_file(&download.path));
        }
    }

    pub(crate) fn forget_history_in_engine(&self, profile: &ProfileId, urls: &[String]) {
        if urls.is_empty() || profile.is_incognito() {
            return;
        }
        let (Some(engine), Some(profile_dir)) = (self.engine(), self.service_profile_dir(profile))
        else {
            return;
        };
        let reply = Services::new(engine.as_ref(), &profile_dir)
            .history()
            .delete_urls(urls);
        self.spawn_under(crate::counted::token(), async move {
            if let Err(problem) = reply.await {
                log::warn!("history pages weren't removed from the engine: {problem}");
            }
        });
    }

    fn test_confirm(&self, question: &Confirmation) -> Option<oneshot::Receiver<bool>> {
        self.test_confirm_titled(question, "Cancel")
    }

    pub(crate) fn a_person_can_see_questions(&self) -> bool {
        let test = std::env::var(crate::control_peer::TEST_ENV).ok();
        !self.config.background
            || crate::menu_test::dialog_test_file(
                self.config.scratch,
                self.config.data_dir.as_deref(),
                test.as_deref(),
            )
            .is_some()
    }

    fn test_confirm_titled(
        &self,
        question: &Confirmation,
        cancel: &str,
    ) -> Option<oneshot::Receiver<bool>> {
        let test = std::env::var(crate::control_peer::TEST_ENV).ok();
        let file = crate::menu_test::dialog_test_file(
            self.config.scratch,
            self.config.data_dir.as_deref(),
            test.as_deref(),
        )?;
        let (answer, reply) = oneshot::channel();
        let _ = answer.send(crate::menu_test::confirm_answer_titled(
            question, cancel, &file,
        ));
        Some(reply)
    }

    pub fn ask_attached(
        &self,
        window: &mut gpui::Window,
        cx: &mut gpui::App,
        question: Confirmation,
    ) -> oneshot::Receiver<bool> {
        if let Some(reply) = self.test_confirm(&question) {
            return reply;
        }
        #[cfg(target_os = "macos")]
        {
            let _ = cx;
            self.ask_with_parent(sheet_parent(window), question)
        }
        #[cfg(not(target_os = "macos"))]
        {
            ardia_ui::prompt_confirmation(window, cx, &question)
        }
    }

    #[cfg(target_os = "macos")]
    fn ask_with_parent(
        &self,
        parent: Option<ardia_engine::NativeWindow>,
        question: Confirmation,
    ) -> oneshot::Receiver<bool> {
        use ardia_engine::macos::dialogs::Alert;
        let (answer, reply) = oneshot::channel();
        let mut alert = Alert::confirm(
            &question.title,
            &question.message,
            &question.confirm,
            "Cancel",
        );
        if question.destructive {
            alert = alert.destructive();
        }
        let shown = alert.show(parent.as_ref());
        self.spawn_under(crate::counted::token(), async move {
            let _ = answer.send(shown.await.is_ok_and(|choice| choice.chose(0)));
        });
        reply
    }

    pub fn hold_confirmations(&self) {
        self.bridge.lock().confirm_hold.get_or_insert_with(Vec::new);
    }

    pub fn held_confirmations(&self) -> usize {
        self.bridge.lock().confirm_hold.as_ref().map_or(0, Vec::len)
    }

    pub fn answer_held_confirmations(&self, yes: bool) {
        let held = self.bridge.lock().confirm_hold.take().unwrap_or_default();
        for answer in held {
            let _ = answer.send(yes);
        }
    }

    pub fn ask_in_window(
        &self,
        window: &WindowId,
        question: Confirmation,
    ) -> oneshot::Receiver<bool> {
        self.ask_in_window_titled(window, question, "Cancel")
    }

    pub fn ask_in_window_titled(
        &self,
        window: &WindowId,
        question: Confirmation,
        cancel: &str,
    ) -> oneshot::Receiver<bool> {
        self.ask_in_window_unless_unshown(window, question, cancel, false)
    }

    pub fn ask_in_window_unless_unshown(
        &self,
        window: &WindowId,
        question: Confirmation,
        cancel: &str,
        unshown: bool,
    ) -> oneshot::Receiver<bool> {
        if let Some(reply) = self.test_confirm_titled(&question, cancel) {
            return reply;
        }
        let (answer, reply) = oneshot::channel();
        let answer = {
            let mut bridge = self.bridge.lock();
            match bridge.confirm_hold.as_mut() {
                Some(held) => {
                    held.push(answer);
                    return reply;
                }
                None => answer,
            }
        };
        #[cfg(target_os = "macos")]
        {
            let shown = self.confirm_alert(window, &question, cancel);
            self.spawn_under(crate::counted::token(), async move {
                let _ = answer.send(shown.await.map_or(unshown, |choice| choice.chose(0)));
            });
        }
        #[cfg(not(target_os = "macos"))]
        {
            let Some(shown) = self.window_prompt(window, question, cancel) else {
                let _ = answer.send(unshown);
                return reply;
            };
            self.spawn_under(crate::counted::token(), async move {
                let _ = answer.send(shown.await.unwrap_or(unshown));
            });
        }
        reply
    }

    pub fn ask_in_window_seen(
        &self,
        window: &WindowId,
        question: Confirmation,
    ) -> oneshot::Receiver<Option<bool>> {
        let (answer, reply) = oneshot::channel();
        let given = self.test_confirm_titled(&question, "Cancel").or_else(|| {
            let mut bridge = self.bridge.lock();
            let held = bridge.confirm_hold.as_mut()?;
            let (said, given) = oneshot::channel();
            held.push(said);
            Some(given)
        });
        if let Some(given) = given {
            self.spawn_under(crate::counted::token(), async move {
                let _ = answer.send(given.await.ok());
            });
            return reply;
        }
        #[cfg(target_os = "macos")]
        {
            let shown = self.confirm_alert(window, &question, "Cancel");
            self.spawn_under(crate::counted::token(), async move {
                let _ = answer.send(
                    shown
                        .await
                        .ok()
                        .filter(|choice| choice.shown)
                        .map(|choice| choice.chose(0)),
                );
            });
        }
        #[cfg(not(target_os = "macos"))]
        {
            let Some(shown) = self.window_prompt(window, question, "Cancel") else {
                let _ = answer.send(None);
                return reply;
            };
            self.spawn_under(crate::counted::token(), async move {
                let _ = answer.send(shown.await.ok());
            });
        }
        reply
    }

    #[cfg(not(target_os = "macos"))]
    fn window_prompt(
        &self,
        window: &WindowId,
        question: Confirmation,
        cancel: &str,
    ) -> Option<oneshot::Receiver<bool>> {
        if !self.a_person_can_see_questions() {
            log::info!("a hidden instance doesn't show {:?}", question.title);
            return None;
        }
        Some(self.ask_confirmation(Some(window.clone()), question, cancel))
    }

    #[cfg(target_os = "macos")]
    fn confirm_alert(
        &self,
        window: &WindowId,
        question: &Confirmation,
        cancel: &str,
    ) -> ardia_engine::Reply<ardia_engine::macos::dialogs::AlertResponse> {
        use ardia_engine::macos::dialogs::Alert;
        let mut alert = Alert::confirm(
            &question.title,
            &question.message,
            &question.confirm,
            cancel,
        );
        if question.destructive {
            alert = alert.destructive();
        }
        let parent = self
            .config
            .hosts_native_windows
            .then(|| self.engine_window(window))
            .flatten()
            .and_then(|engine_window| {
                self.engine()
                    .and_then(|engine| engine.native_window_handle(engine_window).ok())
            });
        alert.show(parent.as_ref())
    }

    pub fn clear_container_data_for(
        &self,
        profile: ProfileId,
        container: ardia_state::ContainerId,
    ) -> oneshot::Receiver<bool> {
        let state = self.store().snapshot();
        let owned = state
            .profiles
            .get(&profile)
            .is_some_and(|owner| owner.container(&container).is_some());
        if !owned {
            let (answer, reply) = oneshot::channel();
            let _ = answer.send(false);
            return reply;
        }
        self.container_work(
            crate::idle_profiles::ContainerWork::Clear,
            crate::reconcile::canonical_profile_folder(&state, &profile),
            self.engine_profile(&profile),
            container,
        )
    }

    pub fn clear_browsing_data_for(
        &self,
        profile: ProfileId,
        request: ClearBrowsingData,
    ) -> oneshot::Receiver<bool> {
        let (answer, reply) = oneshot::channel();
        let kinds = browsing_data_kinds(&request);
        if kinds.is_empty() {
            let _ = answer.send(false);
            return reply;
        }
        let engine_side = (!profile.is_incognito())
            .then(|| self.engine().zip(self.engine_profile(&profile)))
            .flatten();
        if engine_side.is_none() && !profile.is_incognito() {
            let _ = answer.send(false);
            return reply;
        }
        let carry_profile = self.store().snapshot().engine_profile(&profile);
        let holds_carries = request.site_data || request.history;
        let carries_settled =
            holds_carries.then(|| crate::webkit::site_data::begin_site_data_clear(&carry_profile));
        let data_dir = self.config().data_dir.clone();
        struct BrowsingClearGuard {
            data_dir: Option<std::path::PathBuf>,
            profile: Option<String>,
            site_data: bool,
            history: bool,
        }
        impl BrowsingClearGuard {
            fn finish(&mut self, site_data: bool, history: bool) {
                if let Some(profile) = self.profile.take() {
                    crate::webkit::site_data::end_site_data_clear(
                        self.data_dir.as_deref(),
                        &profile,
                        site_data,
                        history,
                    );
                }
            }
        }
        impl Drop for BrowsingClearGuard {
            fn drop(&mut self) {
                self.finish(self.site_data, self.history);
            }
        }
        let mut clear_guard = holds_carries.then(|| BrowsingClearGuard {
            data_dir: data_dir.clone(),
            profile: Some(carry_profile.clone()),
            site_data: false,
            history: false,
        });
        let since = request.since.map(|ms| ms as f64);
        let me = self.weak();
        let consent = crate::counted::token();
        let webkit_profile = self.offers_webkit().then(|| carry_profile.clone());
        self.spawn_under(consent.clone(), async move {
            let carries_drained = match carries_settled {
                Some(settled) => settled.await,
                None => true,
            };
            let cleared = engine_side.map(|(engine, engine_profile)| {
                engine.clear_browsing_data(engine_profile, &kinds, since)
            });
            let mut webkit_cleared = true;
            if let Some(webkit_profile) = webkit_profile {
                let (finished, cleared_webkit) = oneshot::channel();
                crate::webkit::page::clear_browsing_data(
                    &webkit_profile,
                    request.history,
                    request.site_data,
                    request.site_data,
                    request.since.map(|ms| ms as f64),
                    Box::new(move |ok| {
                        let _ = finished.send(ok);
                    }),
                );
                webkit_cleared = cleared_webkit.await.unwrap_or(false);
            }
            let held_back = !carries_drained || !webkit_cleared;
            if held_back {
                ardia_telemetry::counts::add_for(
                    consent.as_ref(),
                    if carries_drained {
                        "browsing_data_clear_webkit_failures"
                    } else {
                        "browsing_data_clear_carry_timeouts"
                    },
                    1,
                );
            }
            if let Some(cleared) = cleared {
                let ok = cleared.await;
                if let Some(guard) = clear_guard.as_mut() {
                    guard.finish(request.site_data, request.history);
                }
                ardia_telemetry::counts::add_for(
                    consent.as_ref(),
                    if ok.is_ok() && !held_back {
                        "browsing_data_clears"
                    } else {
                        "browsing_data_clear_failures"
                    },
                    1,
                );
                if let Err(problem) = ok {
                    log::warn!("browsing data wasn't cleared: {problem}");
                    let _ = answer.send(false);
                    return;
                }
            } else if let Some(guard) = clear_guard.as_mut() {
                guard.finish(request.site_data, request.history);
            }
            if request.history
                && let Some(me) = me.upgrade()
            {
                me.dispatch_quietly(Action::ClearHistory {
                    profile,
                    since: request.since,
                    until: request.started_at,
                });
            }
            let _ = answer.send(!held_back);
        });
        reply
    }
}

struct DownloadFlow {
    state: DownloadState,
    first_seen_ms: f64,
    interrupted: bool,
}

static DOWNLOAD_FLOWS: parking_lot::Mutex<Option<std::collections::HashMap<String, DownloadFlow>>> =
    parking_lot::Mutex::new(None);

fn download_speed_field(bytes: f64, ms: f64) -> Option<&'static str> {
    if bytes.is_nan() || ms.is_nan() || bytes < 1_048_576.0 || ms < 1_000.0 {
        return None;
    }
    let per_second = bytes / (ms / 1000.0);
    Some(if per_second < 100.0 * 1024.0 {
        "download_speeds_under_100kbs"
    } else if per_second < 1024.0 * 1024.0 {
        "download_speeds_under_1mbs"
    } else if per_second < 10.0 * 1024.0 * 1024.0 {
        "download_speeds_under_10mbs"
    } else {
        "download_speeds_10mbs_up"
    })
}

const FOLLOW_UP_MS: f64 = 15_000.0;
const MAX_FOLLOW_UPS: usize = 20;

struct FollowUp {
    until: f64,
    started: u64,
    consent: crate::counted::Token,
}

impl FollowUp {
    fn fields(&self) -> [(&'static str, u64); 2] {
        [
            ("multiple_download_follow_ups", u64::from(self.started > 0)),
            (
                "multiple_download_single_follow_ups",
                u64::from(self.started == 1),
            ),
        ]
    }
}

static FOLLOW_UPS: crate::control_scope::PerScope<Vec<FollowUp>> =
    crate::control_scope::PerScope::new();
static FOLLOW_UPS_SETTLE_ON_TAKE: std::sync::Once = std::sync::Once::new();

fn due_follow_ups(now: f64) -> Vec<FollowUp> {
    FOLLOW_UPS.with(|follow_ups| {
        let (due, waiting) = std::mem::take(follow_ups)
            .into_iter()
            .partition(|follow_up| now >= follow_up.until);
        *follow_ups = waiting;
        due
    })
}

fn settle_follow_ups(now: f64) {
    for follow_up in due_follow_ups(now) {
        for (field, n) in follow_up.fields() {
            ardia_telemetry::counts::add_for(follow_up.consent.as_ref(), field, n);
        }
    }
}

fn settled_follow_ups_at(
    consent: Option<&ardia_telemetry::Consent>,
    now: f64,
) -> serde_json::Map<String, serde_json::Value> {
    let mut fields = std::collections::BTreeMap::<&'static str, u64>::new();
    for follow_up in due_follow_ups(now) {
        if consent.is_none() || follow_up.consent.as_ref() != consent {
            continue;
        }
        for (field, n) in follow_up.fields() {
            if n > 0 {
                *fields.entry(field).or_default() += n;
            }
        }
    }
    fields
        .into_iter()
        .map(|(field, n)| (field.to_owned(), serde_json::json!(n)))
        .collect()
}

pub(crate) fn note_multiple_downloads_allowed() {
    let now = ardia_state::store::now_ms() as f64;
    settle_follow_ups(now);
    let consent = crate::counted::token();
    if !ardia_telemetry::still_valid(consent.as_ref()) {
        return;
    }
    FOLLOW_UPS_SETTLE_ON_TAKE.call_once(|| {
        ardia_telemetry::counts::register_source(|consent| {
            settled_follow_ups_at(consent, ardia_state::store::now_ms() as f64)
        });
    });
    FOLLOW_UPS.with(|follow_ups| {
        while follow_ups.len() >= MAX_FOLLOW_UPS {
            follow_ups.remove(0);
        }
        follow_ups.push(FollowUp {
            until: now + FOLLOW_UP_MS,
            started: 0,
            consent,
        });
    });
}

fn note_follow_up_start() {
    FOLLOW_UPS.with(|follow_ups| {
        if let Some(newest) = follow_ups.last_mut()
            && ardia_telemetry::still_valid(newest.consent.as_ref())
        {
            newest.started += 1;
        }
    });
}

pub(crate) fn note_download_progress(shown: Option<&Download>, listed: Option<&Download>) {
    let Some(listed) =
        listed.filter(|d| d.state == DownloadState::Downloading && !d.path.is_empty())
    else {
        return;
    };
    let unchanged = shown.is_some_and(|shown| {
        shown.state == DownloadState::Downloading
            && shown.received == listed.received
            && shown.total == listed.total
            && shown.speed == listed.speed
    });
    if !unchanged {
        ardia_telemetry::counts::count("download_progress_updates");
    }
}

fn note_download_flow(download: &Download) {
    use ardia_telemetry::counts::count;
    let now = ardia_state::store::now_ms() as f64;
    settle_follow_ups(now);
    let mut flows = DOWNLOAD_FLOWS.lock();
    let flows = flows.get_or_insert_with(std::collections::HashMap::new);
    let id = download.id.as_str();
    let Some(before) = flows.get_mut(id) else {
        if download.state != DownloadState::Downloading {
            return;
        }
        if flows.len() >= 200
            && let Some(oldest) = flows.keys().next().cloned()
        {
            flows.remove(&oldest);
        }
        flows.insert(
            id.to_owned(),
            DownloadFlow {
                state: download.state,
                first_seen_ms: now,
                interrupted: download.received > 0.0 || download.paused,
            },
        );
        count("downloads_started");
        note_follow_up_start();
        return;
    };
    if download.paused {
        before.interrupted = true;
    }
    if before.state == download.state {
        return;
    }
    before.state = download.state;
    match download.state {
        DownloadState::Downloading => return,
        DownloadState::Failed => {
            before.interrupted = true;
            count("downloads_failed");
            return;
        }
        _ => {}
    }
    let Some(done) = flows.remove(id) else {
        return;
    };
    if download.state != DownloadState::Finished {
        return;
    }
    count("downloads_finished");
    if done.interrupted {
        return;
    }
    let started = download
        .start_time
        .filter(|at| at.is_finite() && *at > 1e12 && *at <= now)
        .unwrap_or(done.first_seen_ms);
    if let Some(speed) = download_speed_field(download.received, now - started) {
        count("downloads_timed");
        count(speed);
    }
}

#[cfg(target_os = "macos")]
pub(crate) fn sheet_parent(window: &gpui::Window) -> Option<ardia_engine::NativeWindow> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    let handle = HasWindowHandle::window_handle(window).ok()?;
    let RawWindowHandle::AppKit(appkit) = handle.as_raw() else {
        return None;
    };
    let view = appkit.ns_view.as_ptr().cast::<objc2::runtime::AnyObject>();
    let ns_window: *mut objc2::runtime::AnyObject = unsafe { objc2::msg_send![view, window] };
    if ns_window.is_null() {
        return None;
    }
    unsafe { ardia_engine::macos::retain_window(ns_window.cast()) }
}

#[cfg(test)]
mod tests {

    #[test]
    fn archives_are_told_apart_from_other_downloads() {
        for name in ["a.zip", "a.ZIP", "a.tar.gz", "a.tgz", "a.tar.xz", "a.gz"] {
            assert!(is_archive(&format!("/d/{name}")), "{name}");
        }
        for name in ["a.dmg", "a.pdf", "zip", "a.zip.pdf"] {
            assert!(!is_archive(&format!("/d/{name}")), "{name}");
        }
    }

    #[test]
    fn opening_a_downloaded_zip_reveals_it_once_and_other_files_only_open() {
        let _sharing = crate::telemetry::test_client::start(true);
        let on = ardia_telemetry::consent_now();
        let _ = ardia_telemetry::counts::take(on.as_ref());
        let calls = std::cell::RefCell::new(Vec::new());
        let present = ["/d/Report.zip", "/d/a.pdf"];
        let run = |path: &str| {
            futures::executor::block_on(open_download_with(
                path,
                |path| {
                    calls.borrow_mut().push(("open", path.to_owned()));
                    std::future::ready(present.contains(&path))
                },
                |path| calls.borrow_mut().push(("reveal", path.to_owned())),
            ))
        };
        assert!(run("/d/Report.zip"));
        assert!(run("/d/a.pdf"));
        assert!(!run("/d/gone.zip"), "a missing archive isn't revealed");
        assert_eq!(
            calls.into_inner(),
            [
                ("open", "/d/Report.zip".to_owned()),
                ("reveal", "/d/Report.zip".to_owned()),
                ("open", "/d/a.pdf".to_owned()),
                ("open", "/d/gone.zip".to_owned()),
            ]
        );
        let counts = ardia_telemetry::counts::take(on.as_ref());
        assert_eq!(
            counts
                .get("download_archives_opened")
                .and_then(|v| v.as_u64()),
            Some(1)
        );
    }

    #[test]
    fn an_archive_is_revealed_only_after_its_open_answers_yes() {
        let _sharing = crate::telemetry::test_client::start(true);
        for answer in [true, false] {
            let reveals = std::cell::Cell::new(0);
            let (answered, waiting) = futures::channel::oneshot::channel::<bool>();
            let mut opening = Box::pin(open_download_with(
                "/d/Report.zip",
                |_| async move { waiting.await.unwrap_or(false) },
                |_| reveals.set(reveals.get() + 1),
            ));
            assert_eq!(futures::FutureExt::now_or_never(&mut opening), None);
            assert_eq!(reveals.get(), 0, "Finder waits while the open is pending");
            answered.send(answer).expect("the open is still waiting");
            assert_eq!(futures::executor::block_on(opening), answer);
            assert_eq!(
                reveals.get(),
                usize::from(answer),
                "revealed once after a yes, never after a no"
            );
        }
    }

    use super::*;

    fn downloads_app(launch: &str) -> (Arc<AppCoordinator>, Arc<ardia_engine::MockBrowserEngine>) {
        use ardia_engine::BrowserEngine;
        let store = Arc::new(ardia_state::BrowserStore::in_memory(
            ardia_state::BrowserState::from_session(
                ardia_state::persistence::session::SessionData::fresh(
                    ardia_state::persistence::session::LoadOptions::default(),
                ),
                1_795_000_000_000,
            ),
            ardia_state::ids::IdGen::with_launch(launch),
        ));
        let engine = Arc::new(ardia_engine::MockBrowserEngine::started());
        let shared: Arc<dyn BrowserEngine> = engine.clone();
        let app = AppCoordinator::new(store, shared, crate::CoordinatorConfig::default());
        app.start();
        app.pump();
        (app, engine)
    }

    fn send_download(
        app: &AppCoordinator,
        engine: &ardia_engine::MockBrowserEngine,
        id: &str,
        state: &str,
        received: f64,
    ) {
        use ardia_engine::{DownloadEvent, DownloadItem, EngineEvent};
        engine.emit(EngineEvent::Download(DownloadEvent::Changed {
            profile: None,
            item: Box::new(DownloadItem {
                id: id.into(),
                url: "https://files.example/a.zip".into(),
                filename: "a.zip".into(),
                path: "/tmp/a.zip".into(),
                state: state.into(),
                received,
                total: 100.0,
                ..DownloadItem::default()
            }),
        }));
        app.pump();
    }

    fn taken(field: &str) -> u64 {
        ardia_telemetry::counts::take(ardia_telemetry::consent_now().as_ref())
            .get(field)
            .and_then(serde_json::Value::as_u64)
            .unwrap_or(0)
    }

    #[test]
    fn downloads_after_allowing_multiple_downloads_count_as_follow_ups_once_the_window_ends() {
        use ardia_engine::{EngineEvent, PermissionRequest, PermissionResult};
        use ardia_ui::UiHost as _;
        let _started = crate::telemetry::test_client::start(true);
        let _scope = crate::control_scope::ControlScope::isolated();
        let (app, engine) = downloads_app("download-follow-ups");
        let window = app
            .dispatch_action(Action::OpenWindow {
                kind: ardia_state::windows::WindowKind::Main,
                profile: None,
                url: Some("https://files.example/".into()),
                frame: None,
            })
            .unwrap()
            .window
            .unwrap();
        app.pump();
        let tab = app
            .store()
            .snapshot()
            .active_tab(window.as_str())
            .unwrap()
            .id
            .clone();
        let engine_tab = app.engine_tab(&tab).expect("a live tab");
        let allow = |id: &str| {
            engine.emit(EngineEvent::PermissionRequested {
                tab: Some(engine_tab),
                request: PermissionRequest {
                    id: id.into(),
                    origin: "https://files.example".into(),
                    permissions: vec!["multipleDownloads".into()],
                    ..PermissionRequest::default()
                },
            });
            app.pump();
            app.send(ardia_ui::HostCommand::ResolvePermission {
                request: id.into(),
                result: PermissionResult::Accept,
                remember: false,
            });
            app.pump();
        };
        let later = || ardia_state::store::now_ms() as f64 + FOLLOW_UP_MS + 1.0;
        let _ = taken("multiple_download_follow_ups");
        allow("md-1");
        send_download(&app, &engine, "dl-one", "downloading", 0.0);
        assert_eq!(taken("multiple_download_follow_ups"), 0);
        settle_follow_ups(later());
        let fields = ardia_telemetry::counts::take(ardia_telemetry::consent_now().as_ref());
        assert_eq!(fields["multiple_download_follow_ups"], 1);
        assert_eq!(fields["multiple_download_single_follow_ups"], 1);
        allow("md-2");
        send_download(&app, &engine, "dl-two", "downloading", 0.0);
        send_download(&app, &engine, "dl-three", "downloading", 0.0);
        let settled = settled_follow_ups_at(ardia_telemetry::consent_now().as_ref(), later());
        assert_eq!(settled["multiple_download_follow_ups"], 1);
        assert!(!settled.contains_key("multiple_download_single_follow_ups"));
        allow("md-3");
        settle_follow_ups(later());
        assert_eq!(taken("multiple_download_follow_ups"), 0);
    }

    #[test]
    fn download_progress_is_counted_each_time_a_running_download_shows_new_numbers() {
        let _started = crate::telemetry::test_client::start(true);
        let (app, engine) = downloads_app("download-progress");
        let _ = taken("download_progress_updates");
        send_download(&app, &engine, "dl-progress", "downloading", 10.0);
        send_download(&app, &engine, "dl-progress", "downloading", 10.0);
        send_download(&app, &engine, "dl-progress", "downloading", 40.0);
        send_download(&app, &engine, "dl-progress", "finished", 100.0);
        assert_eq!(taken("download_progress_updates"), 2);
    }

    #[test]
    fn site_data_clears_cookies_and_cache() {
        let request = ClearBrowsingData {
            history: false,
            site_data: true,
            since: None,
            started_at: 0,
        };
        assert_eq!(
            browsing_data_kinds(&request),
            vec![BrowsingDataKind::SiteData, BrowsingDataKind::Cache]
        );
    }

    #[test]
    fn an_unverifiable_supplied_trash_landing_fails_closed() {
        let _started = crate::telemetry::test_client::start(true);
        let dir = tempfile::tempdir().expect("dir");
        let file = dir.path().join("report.pdf");
        std::fs::write(&file, b"pdf").expect("file");
        let path = file.to_string_lossy().into_owned();
        let mut download: Download = serde_json::from_value(serde_json::json!({
            "id": "dl-unverifiable",
            "url": "https://files.example/report.pdf",
            "filename": "report.pdf",
            "path": path,
            "state": "finished",
            "received": 3.0,
            "total": 3.0,
            "startTime": 1000.0,
        }))
        .expect("download");
        download.file = FileIdentity::without_following(&download.path);
        assert!(download.file.is_some());
        let (app, _engine) = downloads_app("unverifiable-landing");
        app.store()
            .dispatch(Action::UpsertDownload {
                download: Box::new(download.clone()),
            })
            .expect("upsert");
        let request = TrashRequest { download };
        fn vanished_landing(_: &str) -> crate::native_ui::Trashed {
            crate::native_ui::Trashed::Moved {
                landed: Some(std::path::PathBuf::from(
                    "/nonexistent/ardia-trash-landing-missing",
                )),
            }
        }
        let _ = taken(TRASH_LANDING_UNKNOWN);
        assert!(!trash_the_downloaded_file(
            app.store(),
            &request,
            vanished_landing
        ));
        assert_eq!(taken(TRASH_LANDING_UNKNOWN), 1);

        let mut unrecorded = request.download;
        unrecorded.id = "dl-unrecorded-unverifiable".into();
        unrecorded.file = None;
        app.store()
            .dispatch(Action::UpsertDownload {
                download: Box::new(unrecorded.clone()),
            })
            .expect("upsert unrecorded");
        let unrecorded_request = TrashRequest {
            download: unrecorded,
        };
        assert!(!trash_the_downloaded_file(
            app.store(),
            &unrecorded_request,
            vanished_landing
        ));
        assert_eq!(taken(TRASH_LANDING_UNKNOWN), 1);
        fn landed_somewhere(_: &str) -> crate::native_ui::Trashed {
            crate::native_ui::Trashed::Moved { landed: None }
        }
        assert!(
            !trash_the_downloaded_file(app.store(), &unrecorded_request, landed_somewhere),
            "a move nothing can check never stands for an unrecorded download"
        );
        assert_eq!(taken(TRASH_LANDING_UNKNOWN), 1);
    }
}
