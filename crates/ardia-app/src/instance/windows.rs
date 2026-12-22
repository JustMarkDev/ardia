use std::fs::{File, Metadata, OpenOptions};
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use crate::cli::LaunchConfig;

use super::{LOCK_FILE, LinkAttempt, LinkDelivery, QueuedRecord, forward_lines_before};

pub fn enqueue(_: &Path, _: &[String]) -> io::Result<PathBuf> {
    Err(io::Error::other("launch links aren't queued here"))
}

pub fn claim_queued(_: &Path) -> Option<Vec<String>> {
    None
}

pub(super) fn take_queued_each(
    _: &Path,
    _: Option<&str>,
    _: impl Fn() -> bool,
    _: impl Fn(&Path) -> bool,
    _: impl FnMut(QueuedRecord),
) {
}

pub(crate) fn finish_queued(_: &Path) -> bool {
    true
}

pub fn take_queued(_: &Path) -> Vec<String> {
    Vec::new()
}

pub fn discard_queued(_: &Path) {}

pub(super) fn open_lock_file(path: &Path) -> io::Result<File> {
    OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(path)
}

pub(super) fn verify_lock_metadata(_path: &Path, _meta: &Metadata) -> io::Result<()> {
    Ok(())
}

fn pid_beside(lock: &Path) -> PathBuf {
    lock.with_extension("pid")
}

fn write_pid_beside(lock: &Path) {
    let beside = pid_beside(lock);
    let staged = lock.with_extension(format!("pid.{}", std::process::id()));
    let written = std::fs::write(&staged, std::process::id().to_string())
        .and_then(|_| std::fs::rename(&staged, &beside));
    if let Err(problem) = written {
        let _ = std::fs::remove_file(&staged);
        log::warn!("a second launch won't see this Ardia's pid: {problem}");
    }
}

pub(super) fn record_lock_pid(path: &Path) {
    write_pid_beside(path);
}

pub(super) fn read_lock_pid(path: &Path, _file: &mut File) -> Option<u32> {
    let mut text = String::new();
    let _ = File::open(pid_beside(path)).and_then(|mut beside| beside.read_to_string(&mut text));
    text.trim().parse().ok()
}

pub(super) fn after_forward(open_urls: &mut Vec<String>, deliveries: &[LinkDelivery]) {
    let mut deliveries = deliveries.iter().copied();
    open_urls.retain(|_| deliveries.next() == Some(LinkDelivery::Pending));
}

pub(super) fn leave_for_later(
    _config: &LaunchConfig,
    _queue: Option<&Path>,
    _who: &str,
) -> Option<i32> {
    None
}

pub(super) fn is_pipe_disconnected_os(problem: &io::Error) -> bool {
    use windows_sys::Win32::Foundation::{
        ERROR_BROKEN_PIPE, ERROR_NO_DATA, ERROR_PIPE_NOT_CONNECTED,
    };
    matches!(
        problem.raw_os_error().map(|code| code as u32),
        Some(ERROR_BROKEN_PIPE | ERROR_NO_DATA | ERROR_PIPE_NOT_CONNECTED)
    )
}

fn wait_for_pipe_retry(deadline: Instant) -> bool {
    let left = deadline.saturating_duration_since(Instant::now());
    if left.is_zero() {
        return false;
    }
    std::thread::sleep(left.min(Duration::from_millis(100)));
    Instant::now() < deadline
}

fn connect_pipe_patiently(
    data: &Path,
    name: &str,
    owner_file: &Path,
    user: &[u8],
    deadline: Instant,
) -> io::Result<crate::ipc::socket::Pipe> {
    use crate::ipc::socket::{Pipe, identity, pipe_names};
    use windows_sys::Win32::Foundation::ERROR_PIPE_BUSY;

    loop {
        let mut problem = io::Error::from(io::ErrorKind::NotFound);
        for candidate in pipe_names(data, name) {
            problem = match Pipe::open(&candidate) {
                Ok(pipe) => {
                    let owner = std::fs::read_to_string(owner_file)
                        .ok()
                        .and_then(|pid| pid.trim().parse().ok());
                    if owner.is_some_and(|pid| identity::server_is(&pipe, user, pid)) {
                        return Ok(pipe);
                    }
                    io::Error::new(
                        io::ErrorKind::PermissionDenied,
                        "the control pipe doesn't belong to the data folder's running Ardia",
                    )
                }
                Err(problem) => problem,
            };
        }
        let retryable = matches!(
            problem.kind(),
            io::ErrorKind::NotFound | io::ErrorKind::PermissionDenied
        ) || problem.raw_os_error() == Some(ERROR_PIPE_BUSY as i32);
        if !retryable || !wait_for_pipe_retry(deadline) {
            return Err(problem);
        }
    }
}

pub(super) fn forward_recording(
    socket: &Path,
    urls: &[String],
    deliveries: &mut [LinkDelivery],
    wait: Duration,
    _: ardia_engine::LinkActivation,
) -> io::Result<()> {
    use crate::ipc::socket::identity;

    const MISSING_USER: &str = "this Windows user's identity can't be read";

    let name =
        crate::ipc::socket::own_pipe_name(socket).ok_or_else(|| io::Error::other(MISSING_USER))?;
    let user = identity::current_user().ok_or_else(|| io::Error::other(MISSING_USER))?;
    let data = socket
        .parent()
        .ok_or_else(|| io::Error::other("the control pipe has no data folder"))?;
    let owner_file = pid_beside(&data.join(LOCK_FILE));
    forward_pipe_links(urls, deliveries, wait, |deadline| {
        connect_pipe_patiently(data, &name, &owner_file, &user, deadline)
    })
}

pub(crate) fn forward_pipe_links(
    urls: &[String],
    deliveries: &mut [LinkDelivery],
    wait: Duration,
    mut connect: impl FnMut(Instant) -> io::Result<crate::ipc::socket::Pipe>,
) -> io::Result<()> {
    const LINK_WAIT: Duration = Duration::from_secs(10);
    const TOTAL_WAIT: Duration = Duration::from_secs(30);

    let connect_deadline = Instant::now() + wait;
    let mut pipe = connect(connect_deadline)?;
    let deadline = Instant::now() + TOTAL_WAIT;
    loop {
        let mut reader = io::BufReader::new(pipe.clone());
        let mut writer = pipe.clone();
        let attempt = forward_lines_before(
            &mut reader,
            &mut writer,
            urls,
            deliveries,
            Default::default(),
            || {
                let now = Instant::now();
                pipe.set_deadline((now + LINK_WAIT).min(deadline));
                now < deadline
            },
        );
        match attempt {
            LinkAttempt::Done => return Ok(()),
            LinkAttempt::Unsent if deliveries.contains(&LinkDelivery::Opened) => {
                return Ok(());
            }
            LinkAttempt::Unsent | LinkAttempt::Full => {}
        }
        drop((reader, writer, pipe));
        let retry_deadline = connect_deadline.min(deadline);
        if !wait_for_pipe_retry(retry_deadline) {
            return Ok(());
        }
        pipe = match connect(retry_deadline) {
            Ok(pipe) => pipe,
            Err(problem) => {
                log::warn!("the running Ardia didn't free a control slot: {problem}");
                return Ok(());
            }
        };
    }
}
