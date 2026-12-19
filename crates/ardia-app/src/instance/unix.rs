use std::fs::{File, Metadata, OpenOptions};
use std::io::{self, BufRead, Read, Write};
use std::os::fd::OwnedFd;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::os::unix::net::UnixStream;
use std::path::{Component, Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use ardia_fs::atomic;
use serde_json::{Value, json};

use crate::cli::LaunchConfig;

use super::{
    LinkDelivery, MAX_QUEUE_FILE, MAX_QUEUE_FILES, MAX_QUEUED_LINKS, QUEUE_LINKS_REFUSED,
    QUEUED_LINK_LIFETIME, forward_lines_before, is_record_name, queueable,
};

mod forward;
pub(super) use forward::window;

const QUEUE_VERSION: u64 = 1;
pub const SYSTEM_ALIASES: &[&str] = &["var", "tmp", "etc"];

fn now_ms() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_millis())
        .unwrap_or_default()
}

struct QueueDir {
    fd: OwnedFd,
}

fn not_private(what: &str) -> io::Error {
    io::Error::new(
        io::ErrorKind::PermissionDenied,
        format!("{what}, so the launch link queue isn't used"),
    )
}

fn is_system_alias(name: &str) -> bool {
    let Ok(root) = atomic::open_dir("/") else {
        return false;
    };
    let trusted_parent =
        atomic::fstat(&root).is_ok_and(|stat| stat.st_uid == 0 && stat.st_mode & 0o022 == 0);
    let Ok(stat) = atomic::fstat_at(&root, name) else {
        return false;
    };
    if !trusted_parent || !atomic::is_symlink(&stat) || stat.st_uid != 0 {
        return false;
    }
    let Ok(target) = atomic::read_link_at(&root, name) else {
        return false;
    };
    target.as_os_str().as_bytes() == format!("private/{name}").as_bytes()
}

fn without_system_alias(path: &Path) -> PathBuf {
    let mut parts = path.components();
    let (Some(Component::RootDir), Some(Component::Normal(first))) = (parts.next(), parts.next())
    else {
        return path.to_path_buf();
    };
    let Some(first) = first
        .to_str()
        .filter(|name| SYSTEM_ALIASES.contains(name) && is_system_alias(name))
    else {
        return path.to_path_buf();
    };
    let mut resolved = PathBuf::from("/private").join(first);
    resolved.extend(parts.map(|part| part.as_os_str()));
    resolved
}

impl QueueDir {
    fn open(queue: &Path, create: bool) -> io::Result<QueueDir> {
        if !queue.is_absolute() {
            return Err(not_private("the queue folder isn't an absolute path"));
        }
        let resolved = without_system_alias(queue);
        let queue = resolved.as_path();
        let parts: Vec<&std::ffi::OsStr> = queue
            .components()
            .filter_map(|part| match part {
                Component::Normal(name) => Some(name),
                _ => None,
            })
            .collect();
        if parts.len() != queue.components().count() - 1 || parts.is_empty() {
            return Err(not_private("the queue folder's path isn't plain"));
        }
        let mut at = atomic::open_dir("/")?;
        let me = unsafe { libc::geteuid() };
        let (last, leading) = parts.split_last().expect("not empty");
        for part in leading {
            let stat = match atomic::fstat_at(&at, part) {
                Ok(stat) => stat,
                Err(problem) if problem.kind() == io::ErrorKind::NotFound && create => {
                    match atomic::mkdir_at(&at, part, 0o700) {
                        Ok(()) => {}
                        Err(err) if err.kind() == io::ErrorKind::AlreadyExists => {}
                        Err(err) => return Err(err),
                    }
                    atomic::fstat_at(&at, part)?
                }
                Err(problem) => return Err(problem),
            };
            if atomic::is_symlink(&stat) {
                return Err(not_private(&format!(
                    "{} is a link",
                    part.to_string_lossy()
                )));
            }
            at = atomic::open_dir_at(&at, part).map_err(|problem| {
                if problem.raw_os_error() == Some(libc::ELOOP) {
                    not_private(&format!("{} is a link", part.to_string_lossy()))
                } else {
                    problem
                }
            })?;
        }
        if create {
            match atomic::mkdir_at(&at, last, 0o700) {
                Ok(()) => {}
                Err(err) if err.kind() == io::ErrorKind::AlreadyExists => {}
                Err(err) => return Err(err),
            }
        }
        let fd = atomic::open_dir_at(&at, last).map_err(|problem| {
            if problem.raw_os_error() == Some(libc::ELOOP) {
                not_private("the queue folder is a link")
            } else {
                problem
            }
        })?;
        let stat = atomic::fstat(&fd)?;
        if stat.st_uid != me {
            return Err(not_private("the queue folder belongs to someone else"));
        }
        if stat.st_mode & 0o777 != 0o700 {
            atomic::fchmod(&fd, 0o700)?;
        }
        if atomic::fstat(&fd)?.st_mode & 0o777 != 0o700 {
            return Err(not_private("the queue folder isn't private"));
        }
        Ok(QueueDir { fd })
    }

    fn names(&self) -> Vec<String> {
        let Ok(entries) = atomic::read_dir_names_matching(&self.fd, MAX_QUEUE_FILES * 4, |name| {
            name.to_str().is_some_and(is_record_name)
        }) else {
            return Vec::new();
        };
        let mut names: Vec<String> = entries
            .into_iter()
            .filter_map(|entry| entry.into_string().ok())
            .collect();
        names.sort();
        names
    }

    fn read(&self, name: &str) -> Option<Vec<u8>> {
        let fd = atomic::open_at(
            &self.fd,
            name,
            libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_NONBLOCK,
            0,
        )
        .ok()?;
        let file = File::from(fd);
        let meta = file.metadata().ok()?;
        if !meta.is_file() || meta.len() > MAX_QUEUE_FILE {
            return None;
        }
        let mut bytes = Vec::new();
        (&file)
            .take(MAX_QUEUE_FILE + 1)
            .read_to_end(&mut bytes)
            .ok()?;
        (bytes.len() as u64 <= MAX_QUEUE_FILE).then_some(bytes)
    }

    fn remove(&self, name: &str) -> bool {
        atomic::unlink_at(&self.fd, name).is_ok()
    }

    fn write(&self, name: &str, body: &[u8]) -> io::Result<()> {
        let staging = format!(".{name}.tmp");
        let fd = atomic::create_file_excl_at(&self.fd, &staging, 0o600)?;
        let mut file = File::from(fd);
        let written = file
            .write_all(body)
            .and_then(|()| atomic::rename_at(&self.fd, &staging, &self.fd, name));
        if written.is_err() {
            let _ = atomic::unlink_at(&self.fd, &staging);
        }
        written
    }
}

struct Record {
    queued_at: u128,
    urls: Vec<String>,
}

fn parse_record(bytes: &[u8]) -> Option<Record> {
    let saved: Value = serde_json::from_slice(bytes).ok()?;
    let fields = saved.as_object()?;
    if fields.len() != 3 || saved["version"].as_u64() != Some(QUEUE_VERSION) {
        return None;
    }
    let queued_at = u128::from(saved["queuedAt"].as_u64()?);
    let urls = saved["urls"]
        .as_array()?
        .iter()
        .map(|url| url.as_str().map(str::to_owned))
        .collect::<Option<Vec<String>>>()?;
    Some(Record { queued_at, urls })
}

fn openable_links(record: Record) -> Vec<String> {
    let now = now_ms();
    let fresh =
        record.queued_at <= now && now - record.queued_at < QUEUED_LINK_LIFETIME.as_millis();
    if !fresh {
        return Vec::new();
    }
    record
        .urls
        .into_iter()
        .filter(|url| crate::links::is_openable(url))
        .take(MAX_QUEUED_LINKS)
        .collect()
}

pub fn enqueue(queue: &Path, urls: &[String]) -> io::Result<PathBuf> {
    let dir = QueueDir::open(queue, true)?;
    let name = format!("{:020}-{}.json", now_ms(), uuid::Uuid::new_v4().simple());
    let kept = queueable(urls);
    let body = serde_json::to_vec(&json!({
        "version": QUEUE_VERSION,
        "queuedAt": now_ms() as u64,
        "urls": kept,
    }))?;
    if body.len() as u64 > MAX_QUEUE_FILE {
        return Err(io::Error::new(
            io::ErrorKind::FileTooLarge,
            "these links are too long to keep for the running Ardia",
        ));
    }
    dir.write(&name, &body)?;
    Ok(queue.join(name))
}

fn claim_in(dir: &QueueDir, name: &str) -> Option<Vec<String>> {
    let record = parse_record(&dir.read(name)?)?;
    dir.remove(name).then(|| openable_links(record))
}

pub fn claim_queued(file: &Path) -> Option<Vec<String>> {
    let name = file.file_name()?.to_str()?;
    if !is_record_name(name) {
        return None;
    }
    let dir = QueueDir::open(file.parent()?, false).ok()?;
    claim_in(&dir, name)
}

pub(super) fn take_queued_each(
    queue: &Path,
    first: Option<&str>,
    stop: impl Fn() -> bool,
    mut take: impl FnMut(Vec<String>),
) {
    let Ok(dir) = QueueDir::open(queue, false) else {
        return;
    };
    let named = first.filter(|name| is_record_name(name));
    let mut claimed = 0;
    if let Some(urls) = named
        .filter(|_| !stop())
        .and_then(|name| claim_in(&dir, name))
    {
        claimed += 1;
        take(urls);
    }
    for name in dir.names() {
        if claimed == MAX_QUEUE_FILES || stop() {
            return;
        }
        if let Some(urls) = claim_in(&dir, &name) {
            claimed += 1;
            take(urls);
        }
    }
}

pub fn take_queued(queue: &Path) -> Vec<String> {
    let mut taken = Vec::new();
    take_queued_each(queue, None, || false, |urls| taken.extend(urls));
    taken
}

pub fn discard_queued(queue: &Path) {
    let Ok(dir) = QueueDir::open(queue, false) else {
        return;
    };
    for name in dir.names() {
        if dir.read(&name).as_deref().and_then(parse_record).is_some() {
            dir.remove(&name);
        }
    }
}

pub(super) fn open_lock_file(path: &Path) -> io::Result<File> {
    OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .custom_flags(libc::O_NOFOLLOW)
        .mode(ardia_state::persistence::PRIVATE_FILE_MODE)
        .open(path)
        .map_err(|problem| {
            if problem.raw_os_error() == Some(libc::ELOOP) {
                return io::Error::new(
                    io::ErrorKind::InvalidInput,
                    format!("{} is a link, so it can't be the lock", path.display()),
                );
            }
            problem
        })
}

pub(super) fn verify_lock_metadata(path: &Path, meta: &Metadata) -> io::Result<()> {
    if meta.nlink() != 1 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!(
                "{} has other names, so it can't be the lock",
                path.display()
            ),
        ));
    }
    Ok(())
}

pub(super) fn record_lock_pid(_path: &Path) {}

pub(super) fn read_lock_pid(_path: &Path, file: &mut File) -> Option<u32> {
    let mut text = String::new();
    let _ = file.read_to_string(&mut text);
    text.trim().parse().ok()
}

pub(super) fn after_forward(_open_urls: &mut Vec<String>, _deliveries: &[LinkDelivery]) {}

pub(super) fn leave_for_later(
    config: &LaunchConfig,
    queue: Option<&Path>,
    who: &str,
) -> Option<i32> {
    let queue = queue.filter(|_| !config.open_urls.is_empty())?;
    let folder = config.data_dir.display();
    let asked = config.open_urls.len();
    let accepted = queueable(&config.open_urls).len();
    if accepted < asked {
        ardia_telemetry::counts::add(QUEUE_LINKS_REFUSED, (asked - accepted) as u64);
    }
    if accepted == 0 {
        eprintln!("{who} is still starting with {folder}, and none of these links can be opened.");
        return Some(1);
    }
    let file = match enqueue(queue, &config.open_urls) {
        Ok(file) => file,
        Err(problem) => {
            log::warn!("couldn't keep the links for the running Ardia: {problem}");
            return None;
        }
    };
    let delivered = || {
        if accepted == asked {
            return Some(0);
        }
        eprintln!(
            "{who} is running with {folder}, but it opened only {accepted} of {asked} links."
        );
        Some(1)
    };
    if UnixStream::connect(config.socket_path()).is_ok() {
        let socket = config.socket_path();
        let record = file.file_name().and_then(|name| name.to_str());
        let mut running = match RunningArdia::connect(&socket, Duration::from_secs(2)) {
            Ok(running) => running,
            Err(problem) => {
                log::warn!("the running Ardia didn't take the queued links: {problem}");
                return None;
            }
        };
        let reply = running.ask(
            0,
            crate::control_protocol::OPEN_QUEUED,
            json!({ "record": record.unwrap_or_default() }),
        );
        let gone = std::fs::symlink_metadata(&file)
            .is_err_and(|problem| problem.kind() == io::ErrorKind::NotFound);
        return match reply {
            Ok(Reply::Answered(_)) if gone => delivered(),
            Ok(Reply::Refused { code, message })
                if code == "unknown_method" || message == crate::control_protocol::CONTROL_OFF =>
            {
                log::info!("the running Ardia is an older build, so the links go over the socket");
                if gone {
                    return delivered();
                }
                let urls: Vec<String> = queueable(&config.open_urls).into_iter().cloned().collect();
                match forward::confirmed(&mut running, &urls) {
                    Ok(confirmed) if confirmed == urls.len() => {
                        claim_queued(&file);
                        delivered()
                    }
                    _ => None,
                }
            }
            Ok(Reply::Answered(_)) => {
                log::warn!(
                    "the running Ardia reads another launch queue, so it can't take the links"
                );
                None
            }
            Ok(Reply::Later) => {
                log::warn!("the running Ardia didn't answer in time, so it may not have the links");
                None
            }
            Ok(Reply::Refused { message, .. }) => {
                log::warn!("the running Ardia didn't take the queued links: {message}");
                None
            }
            Err(problem) => {
                log::warn!("the running Ardia didn't take the queued links: {problem}");
                None
            }
        };
    }
    if accepted < asked {
        eprintln!(
            "{who} is still starting with {folder}; it will open {accepted} of {asked} links when it's ready, and the others can't be opened."
        );
        return Some(1);
    }
    match config.open_urls.len() {
        1 => println!(
            "{who} is still starting with {folder}; it will open the link when it's ready."
        ),
        n => println!(
            "{who} is still starting with {folder}; it will open the {n} links when it's ready."
        ),
    }
    Some(0)
}

fn connect_patiently(socket: &Path, wait: Duration) -> io::Result<UnixStream> {
    let deadline = Instant::now() + wait;
    loop {
        match UnixStream::connect(socket) {
            Ok(stream) => return Ok(stream),
            Err(problem)
                if Instant::now() < deadline
                    && matches!(
                        problem.kind(),
                        io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused
                    ) =>
            {
                std::thread::sleep(Duration::from_millis(100));
            }
            Err(problem) => return Err(problem),
        }
    }
}

struct RunningArdia {
    reader: io::BufReader<UnixStream>,
    writer: UnixStream,
}

impl RunningArdia {
    fn connect(socket: &Path, wait: Duration) -> io::Result<Self> {
        let stream = connect_patiently(socket, wait)?;
        stream.set_read_timeout(Some(Duration::from_secs(10)))?;
        stream.set_write_timeout(Some(Duration::from_secs(10)))?;
        Ok(Self {
            reader: io::BufReader::new(stream.try_clone()?),
            writer: stream,
        })
    }

    fn ask(&mut self, id: usize, method: &str, params: Value) -> io::Result<Reply> {
        writeln!(
            self.writer,
            "{}",
            json!({ "id": id, "method": method, "params": params })
        )?;
        let mut line = String::new();
        let limit = crate::ipc::socket::MAX_LINE as u64;
        if (&mut self.reader).take(limit).read_line(&mut line)? == 0 {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "the running Ardia hung up",
            ));
        }
        let mut reply: Value = serde_json::from_str(&line)
            .map_err(|problem| io::Error::new(io::ErrorKind::InvalidData, problem))?;
        let answers_this = reply.get("id") == Some(&json!(id));
        let answers_the_connection = reply.get("id").is_none_or(Value::is_null);
        if !answers_this && !(answers_the_connection && reply.get("error").is_some()) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "the running Ardia answered another request",
            ));
        }
        let Some(error) = reply.get("error") else {
            return if let Some(result) = reply.get_mut("result") {
                Ok(Reply::Answered(result.take()))
            } else {
                Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "the running Ardia's answer has no result",
                ))
            };
        };
        let message = error
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or("the running Ardia refused")
            .to_owned();
        if !answers_this {
            return Err(io::Error::other(message));
        }
        if message == crate::control_protocol::NO_ANSWER_IN_TIME {
            return Ok(Reply::Later);
        }
        let code = error
            .get("code")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned();
        Ok(Reply::Refused { code, message })
    }
}

enum Reply {
    Answered(Value),
    Later,
    Refused { code: String, message: String },
}

pub(super) fn is_pipe_disconnected_os(_problem: &io::Error) -> bool {
    false
}

pub(super) fn forward_recording(
    socket: &Path,
    urls: &[String],
    deliveries: &mut [LinkDelivery],
    wait: Duration,
    activation: ardia_engine::LinkActivation,
) -> io::Result<()> {
    let stream = connect_patiently(socket, wait)?;
    stream.set_read_timeout(Some(Duration::from_secs(10)))?;
    stream.set_write_timeout(Some(Duration::from_secs(10)))?;
    let mut reader = io::BufReader::new(stream.try_clone()?);
    let mut writer = stream;
    forward_lines_before(
        &mut reader,
        &mut writer,
        urls,
        deliveries,
        activation,
        || true,
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::instance::{LOCK_FILE, claim, hand_off_with, queue_in};

    #[test]
    fn a_linked_lock_file_is_refused_and_its_target_kept() {
        let dir = tempfile::tempdir().unwrap();
        let sentinel = dir.path().join("sentinel");
        std::fs::write(&sentinel, b"keep me").unwrap();
        let data = dir.path().join("data");
        std::fs::create_dir_all(&data).unwrap();
        std::os::unix::fs::symlink(&sentinel, data.join(LOCK_FILE)).unwrap();
        let refused = claim(&data).unwrap_err();
        assert_eq!(refused.kind(), io::ErrorKind::InvalidInput, "{refused}");
        assert_eq!(std::fs::read(&sentinel).unwrap(), b"keep me");
        std::fs::remove_file(data.join(LOCK_FILE)).unwrap();
        std::fs::hard_link(&sentinel, data.join(LOCK_FILE)).unwrap();
        let refused = claim(&data).unwrap_err();
        assert_eq!(refused.kind(), io::ErrorKind::InvalidInput, "{refused}");
        assert_eq!(
            std::fs::read(&sentinel).unwrap(),
            b"keep me",
            "a second name for a file is refused too"
        );
        std::fs::remove_file(data.join(LOCK_FILE)).unwrap();
        std::fs::create_dir(data.join(LOCK_FILE)).unwrap();
        assert!(claim(&data).is_err(), "a folder can't be the lock either");
    }

    #[test]
    fn links_from_a_launch_while_the_first_is_still_deciding_wait_for_it() {
        let data = tempfile::tempdir().unwrap();
        let cache = tempfile::tempdir().unwrap();
        let queue = queue_in(cache.path(), data.path());
        let parsed = crate::cli::parse(
            [
                "ardia".into(),
                "--data-dir".into(),
                data.path().as_os_str().to_owned(),
                "https://example.com/a".into(),
                "https://example.com/b".into(),
            ],
            &|_| None,
        );
        let crate::cli::CliOutcome::Run(mut config) = parsed else {
            panic!("no launch config");
        };
        assert!(config.startup.ipc);
        let code = hand_off_with(
            &mut config,
            Some(1),
            Duration::from_millis(200),
            Some(&queue),
        );
        assert_eq!(
            code, 0,
            "the links wait for the running Ardia instead of being lost"
        );
        assert_eq!(
            take_queued(&queue),
            ["https://example.com/a", "https://example.com/b"]
        );
        assert!(
            take_queued(&queue).is_empty(),
            "each link is delivered once"
        );
        assert!(
            !queue.starts_with(data.path()),
            "the queue lives outside the profile"
        );
    }

    #[test]
    fn a_timed_out_unix_link_and_an_opened_link_report_partial_delivery() {
        use std::os::unix::net::UnixListener;

        let data = tempfile::tempdir().unwrap();
        let parsed = crate::cli::parse(
            [
                "ardia".into(),
                "--data-dir".into(),
                data.path().as_os_str().to_owned(),
                "https://example.com/a".into(),
                "https://example.com/b".into(),
            ],
            &|_| None,
        );
        let crate::cli::CliOutcome::Run(mut config) = parsed else {
            panic!("no launch config");
        };
        let listener = UnixListener::bind(config.socket_path()).unwrap();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(3)))
                .unwrap();
            let mut reader = io::BufReader::new(stream.try_clone().unwrap());
            let replies = [
                json!({
                    "id": 0,
                    "error": { "code": "busy", "message": crate::control_protocol::NO_ANSWER_IN_TIME }
                }),
                json!({ "id": 1, "result": { "opened": true } }),
            ];
            for (index, reply) in replies.into_iter().enumerate() {
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                let request: Value = serde_json::from_str(&line).unwrap();
                assert_eq!(request["id"], index);
                assert_eq!(request["method"], "open_url");
                writeln!(stream, "{reply}").unwrap();
            }
        });

        let exit = hand_off_with(&mut config, None, Duration::from_secs(3), None);
        server.join().unwrap();
        assert_eq!(exit, 1);
    }

    #[test]
    fn a_queued_link_stays_until_the_running_ardia_takes_it() {
        use std::os::unix::net::UnixListener;

        let data = tempfile::tempdir().unwrap();
        let cache = tempfile::tempdir().unwrap();
        let queue = queue_in(cache.path(), data.path());
        let parsed = crate::cli::parse(
            [
                "ardia".into(),
                "--data-dir".into(),
                data.path().as_os_str().to_owned(),
                "https://example.com/a".into(),
            ],
            &|_| None,
        );
        let crate::cli::CliOutcome::Run(config) = parsed else {
            panic!("no launch config");
        };
        let socket = config.socket_path();
        let serve = |drains: bool| {
            let _ = std::fs::remove_file(&socket);
            let listener = UnixListener::bind(&socket).unwrap();
            let queue = queue.clone();
            std::thread::spawn(move || {
                let mut taken = Vec::new();
                for stream in listener.incoming().take(2) {
                    let mut stream = stream.unwrap();
                    let mut line = String::new();
                    if !drains || io::BufReader::new(&stream).read_line(&mut line).unwrap() == 0 {
                        continue;
                    }
                    let asked: Value = serde_json::from_str(&line).unwrap();
                    assert_eq!(asked["method"], crate::control_protocol::OPEN_QUEUED);
                    let record = asked["params"]["record"].as_str().unwrap();
                    assert!(is_record_name(record), "{record} names a queue record");
                    take_queued_each(&queue, Some(record), || false, |urls| taken.push(urls));
                    writeln!(stream, "{}", json!({ "id": 0, "result": {} })).unwrap();
                }
                taken
            })
        };
        let finish = |server: std::thread::JoinHandle<Vec<Vec<String>>>| {
            let _ = UnixStream::connect(&socket);
            server.join().unwrap()
        };

        let hangs_up = serve(false);
        assert_eq!(
            leave_for_later(&config, Some(&queue), "Another Ardia"),
            None
        );
        finish(hangs_up);
        assert_eq!(
            take_queued(&queue),
            ["https://example.com/a"],
            "a running Ardia that hangs up leaves the link queued"
        );

        let drains = serve(true);
        assert_eq!(
            leave_for_later(&config, Some(&queue), "Another Ardia"),
            Some(0)
        );
        assert_eq!(finish(drains), [["https://example.com/a"]]);
        assert!(take_queued(&queue).is_empty(), "the link is opened once");
    }

    #[test]
    fn a_queued_link_is_claimed_once_and_stale_or_foreign_files_are_dropped() {
        let cache = tempfile::tempdir().unwrap();
        let queue = cache.path().join("launch-links-x");
        let file = enqueue(&queue, &["https://example.com".to_owned()]).unwrap();
        assert_eq!(
            claim_queued(&file),
            Some(vec!["https://example.com".to_owned()])
        );
        assert_eq!(claim_queued(&file), None, "already claimed");
        std::fs::write(
            queue.join("00000000000000000001-0123456789abcdef0123456789abcdef.json"),
            json!({"version": 1, "queuedAt": 1, "urls": ["https://old.example"]}).to_string(),
        )
        .unwrap();
        std::fs::write(
            queue.join("00000000000000000002-0123456789abcdef0123456789abcdee.json"),
            json!({"version": 2, "queuedAt": now_ms() as u64, "urls": ["https://x.example"]})
                .to_string(),
        )
        .unwrap();
        assert!(take_queued(&queue).is_empty());
        let left: Vec<String> = std::fs::read_dir(&queue)
            .unwrap()
            .flatten()
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(
            left,
            ["00000000000000000002-0123456789abcdef0123456789abcdee.json"],
            "a stale record is dropped, a file of another version isn't a record and stays"
        );
        enqueue(&queue, &["https://example.com".to_owned()]).unwrap();
        discard_queued(&queue);
        assert!(take_queued(&queue).is_empty(), "a refused start drops them");
    }

    #[test]
    fn unreadable_records_never_use_up_the_claims_of_a_launch() {
        let cache = tempfile::tempdir().unwrap();
        let queue = cache.path().join("launch-links-x");
        enqueue(&queue, &["https://example.com/first".to_owned()]).unwrap();
        for n in 0..MAX_QUEUE_FILES {
            std::fs::write(
                queue.join(format!("{:020}-{:032x}.json", n + 1, n)),
                b"not a record",
            )
            .unwrap();
        }
        assert_eq!(
            take_queued(&queue),
            vec!["https://example.com/first".to_owned()],
            "a launch still takes the link behind {MAX_QUEUE_FILES} unreadable files"
        );
    }

    #[test]
    fn a_launch_that_queues_only_some_of_its_links_says_so_and_fails() {
        let _quiet = crate::telemetry::test_client::quiet_unless_counting();
        let cache = tempfile::tempdir().unwrap();
        let data = tempfile::tempdir().unwrap();
        let queue = cache.path().join("launch-links-x");
        let config = |urls: &[&str]| LaunchConfig {
            program: "ardia".into(),
            data_dir: data.path().to_path_buf(),
            scratch: true,
            data_dir_from_env: false,
            engine: crate::cli::EngineChoice::Mock,
            background: true,
            startup: crate::cli::StartupOptions {
                onboarding: false,
                ipc: true,
                safe_mode: false,
            },
            overrides: crate::cli::LaunchOverrides {
                force_low_power: false,
                force_release_notes: false,
            },
            engine_flags: crate::cli::EngineFlags {
                allow_audio: false,
                allow_occlusion: false,
                tab_freezing: true,
            },
            remote_debugging_port: None,
            open_urls: urls.iter().map(|url| (*url).to_owned()).collect(),
            switches: Vec::new(),
            framework: None,
            named_engine_dir: None,
            kept_engine_dir: None,
        };
        assert_eq!(
            leave_for_later(&config(&["https://example.com/a"]), Some(&queue), "Ardia"),
            Some(0)
        );
        assert_eq!(
            leave_for_later(
                &config(&["https://example.com/b", "   "]),
                Some(&queue),
                "Ardia"
            ),
            Some(1),
            "a link the queue refused isn't reported as opened"
        );
        assert_eq!(
            leave_for_later(&config(&["   "]), Some(&queue), "Ardia"),
            Some(1)
        );
        let mut taken = take_queued(&queue);
        taken.sort();
        assert_eq!(
            taken,
            vec![
                "https://example.com/a".to_owned(),
                "https://example.com/b".to_owned()
            ]
        );
    }

    #[test]
    fn only_queue_records_are_ever_removed_from_the_queue_folder() {
        let cache = tempfile::tempdir().unwrap();
        let queue = cache.path().join("launch-links-x");
        enqueue(&queue, &["https://example.com/a".to_owned()]).unwrap();
        let notes = queue.join("notes.json");
        std::fs::write(&notes, b"{\"mine\":true}").unwrap();
        let lookalike = queue.join("00000000000000000001-0123456789abcdef0123456789abcdef.json");
        std::fs::write(&lookalike, b"{\"version\":1,\"not\":\"a record\"}").unwrap();
        assert_eq!(take_queued(&queue), ["https://example.com/a"]);
        discard_queued(&queue);
        assert_eq!(std::fs::read(&notes).unwrap(), b"{\"mine\":true}");
        assert!(
            lookalike.exists(),
            "a file that doesn't parse as a queue record stays"
        );
    }

    #[test]
    fn a_queue_folder_behind_a_link_is_never_read_or_cleared() {
        let cache = tempfile::tempdir().unwrap();
        let elsewhere = tempfile::tempdir().unwrap();
        let real = elsewhere.path().join("real");
        enqueue(&real, &["https://example.com/a".to_owned()]).unwrap();
        let before: Vec<_> = std::fs::read_dir(&real)
            .unwrap()
            .flatten()
            .map(|e| e.path())
            .collect();
        let queue = cache.path().join("launch-links-x");
        std::os::unix::fs::symlink(&real, &queue).unwrap();
        assert!(
            take_queued(&queue).is_empty(),
            "nothing is taken through a link"
        );
        discard_queued(&queue);
        for file in &before {
            assert!(
                file.exists(),
                "{} was removed through a link",
                file.display()
            );
        }
        assert!(enqueue(&queue, &["https://example.com/b".to_owned()]).is_err());
        let parent_link = cache.path().join("cache-link");
        std::os::unix::fs::symlink(elsewhere.path(), &parent_link).unwrap();
        assert!(
            take_queued(&parent_link.join("real")).is_empty(),
            "a link earlier in the path"
        );
        for file in &before {
            assert!(file.exists());
        }
    }

    #[test]
    fn queued_links_get_the_same_checks_as_links_sent_over_the_socket() {
        let cache = tempfile::tempdir().unwrap();
        let queue = cache.path().join("launch-links-x");
        let long = format!("https://example.com/{}", "a".repeat(40 * 1024));
        enqueue(
            &queue,
            &[
                "https://example.com/ok".to_owned(),
                "https://example.com/\u{7}bell".to_owned(),
                long,
            ],
        )
        .unwrap();
        assert_eq!(take_queued(&queue), ["https://example.com/ok"]);
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            std::fs::metadata(&queue).unwrap().permissions().mode() & 0o777,
            0o700
        );
    }

    #[cfg(target_os = "macos")]
    mod system_aliases {
        use super::*;

        #[test]
        fn a_system_link_that_isnt_a_root_alias_is_never_followed() {
            let link = Path::new("/usr/share/zoneinfo");
            if !std::fs::symlink_metadata(link).is_ok_and(|meta| meta.file_type().is_symlink()) {
                return;
            }
            let opened = QueueDir::open(&link.join("America"), false);
            let Err(problem) = opened else {
                panic!("a queue folder was opened through a link");
            };
            assert!(
                problem.to_string().contains("zoneinfo") && problem.to_string().contains("link"),
                "refused at the link itself: {problem}"
            );
        }

        #[test]
        fn only_the_root_system_aliases_are_resolved_and_nothing_after_them() {
            assert_eq!(
                without_system_alias(Path::new("/var/folders/x/T")),
                Path::new("/private/var/folders/x/T")
            );
            assert_eq!(
                without_system_alias(Path::new("/tmp/a")),
                Path::new("/private/tmp/a")
            );
            assert_eq!(
                without_system_alias(Path::new("/usr/share/zoneinfo")),
                Path::new("/usr/share/zoneinfo"),
                "only a root alias, never a link deeper down"
            );
            assert_eq!(
                without_system_alias(Path::new("/Users/me/var/x")),
                Path::new("/Users/me/var/x")
            );
        }
    }
}
