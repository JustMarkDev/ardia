mod browsing_data;
mod dialogs;
mod file_icons;

#[cfg(not(any(unix, windows)))]
#[path = "library_actions/fallback.rs"]
mod files;
#[cfg(unix)]
#[path = "library_actions/unix.rs"]
mod files;
#[cfg(windows)]
#[path = "library_actions/windows.rs"]
mod files;

pub use browsing_data::browsing_data_kinds;
#[cfg(target_os = "macos")]
pub(crate) use dialogs::sheet_parent;
pub use file_icons::*;
pub(crate) use files::exclusive_rename_path;
#[cfg(all(unix, any(test, not(target_os = "macos"))))]
pub(crate) use files::platform::rename_into_dir;
use files::{identity_without_following, open_without_following, regular_file_identity};

use std::sync::Arc;

use ardia_state::downloads::{Download, DownloadState, FileIdentity, TrashRequest};
use futures::channel::oneshot;

use crate::coordinator::AppCoordinator;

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

impl AppCoordinator {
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

    pub(crate) fn open_if_done(&self, download: &Download, new_live: bool) {
        note_download_flow(download, new_live);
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

static FOLLOW_UPS: crate::control_scope::PerScope<
    ardia_engine::recent::Ring<FollowUp, MAX_FOLLOW_UPS>,
> = crate::control_scope::PerScope::new();
static FOLLOW_UPS_SETTLE_ON_TAKE: std::sync::Once = std::sync::Once::new();

fn due_follow_ups(now: f64) -> Vec<FollowUp> {
    FOLLOW_UPS.with(|follow_ups| {
        let mut due = Vec::new();
        for _ in 0..follow_ups.len() {
            let item = follow_ups.pop_front().unwrap();
            if now >= item.until {
                due.push(item);
            } else {
                follow_ups.push(item);
            }
        }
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
        follow_ups.push(FollowUp {
            until: now + FOLLOW_UP_MS,
            started: 0,
            consent,
        });
    });
}

fn note_follow_up_start() {
    FOLLOW_UPS.with(|follow_ups| {
        if let Some(newest) = follow_ups.back_mut()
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

fn note_download_failure(download: &Download) {
    use ardia_telemetry::counts::count;
    count("downloads_failed");
    if let Some(reason) = download.failure_reason {
        use ardia_state::downloads::DownloadFailureReason::*;
        count(match reason {
            AccessDenied => "download_failed_access_denied",
            DiskFull => "download_failed_disk_full",
            PathTooLong => "download_failed_path_too_long",
            InvalidPath => "download_failed_invalid_path",
            FileTooLarge => "download_failed_file_too_large",
            File => "download_failed_file",
            Blocked => "download_failed_blocked",
            Network => "download_failed_network",
            Server => "download_failed_server",
            Transient => "download_failed_transient",
        });
    }
}

fn note_download_flow(download: &Download, new_live: bool) {
    use ardia_telemetry::counts::count;
    let now = ardia_state::store::now_ms() as f64;
    settle_follow_ups(now);
    let mut flows = DOWNLOAD_FLOWS.lock();
    let flows = flows.get_or_insert_with(std::collections::HashMap::new);
    let id = download.id.as_str();
    let Some(before) = flows.get_mut(id) else {
        if new_live && download.state == DownloadState::Failed {
            note_download_failure(download);
        }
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
            note_download_failure(download);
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

#[cfg(test)]
mod tests;
