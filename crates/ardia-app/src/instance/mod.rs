use std::fs::{File, TryLockError};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use ardia_engine::LinkActivation;
use ardia_platform::OsKind;

use crate::cli::LaunchConfig;

#[cfg(unix)]
pub(crate) mod unix;
#[cfg(windows)]
mod windows;

#[cfg(unix)]
use unix as platform;
#[cfg(windows)]
use windows as platform;

pub(crate) use platform::finish_queued;
pub use platform::{claim_queued, discard_queued, enqueue, take_queued};
#[cfg(unix)]
pub use unix::SYSTEM_ALIASES;
#[cfg(unix)]
pub(crate) use unix::window as forward_window;
#[cfg(all(test, windows))]
pub(crate) use windows::forward_pipe_links;

pub const LOCK_FILE: &str = "ardia.lock";
pub const HAND_OFF_WAIT: Duration = Duration::from_secs(15);
pub const QUEUED_LINK_LIFETIME: Duration = Duration::from_secs(10 * 60);
pub const MAX_QUEUED_LINKS: usize = 64;
pub const MAX_QUEUE_FILES: usize = 64;
pub const MAX_QUEUE_FILE: u64 = 1024 * 1024;
pub const QUEUED_LINKS: &str = "launch_queued_links";
pub const QUEUE_LINKS_REFUSED: &str = "launch_queue_links_refused";

pub fn queue_in(cache_root: &Path, data_dir: &Path) -> PathBuf {
    cache_root.join(format!(
        "launch-links-{}",
        crate::adopt::data_dir_key(data_dir)
    ))
}

pub fn launch_queue(data_dir: &Path) -> Option<PathBuf> {
    crate::adopt::cache_root(&|name| std::env::var(name).ok()).map(|root| queue_in(&root, data_dir))
}

pub fn is_record_name(name: &str) -> bool {
    let Some(stem) = name.strip_suffix(".json") else {
        return false;
    };
    let Some((stamp, id)) = stem.split_once('-') else {
        return false;
    };
    stamp.len() == 20
        && stamp.bytes().all(|b| b.is_ascii_digit())
        && id.len() == 32
        && id
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}

pub fn queueable(urls: &[String]) -> Vec<&String> {
    urls.iter()
        .filter(|url| crate::links::is_openable(url))
        .take(MAX_QUEUED_LINKS)
        .collect()
}

#[derive(Debug)]
pub(crate) struct QueuedRecord {
    pub file: PathBuf,
    pub urls: Vec<String>,
}

pub fn deliver_queued(
    data_dir: &Path,
    first: Option<&str>,
    coordinator: &crate::coordinator::AppCoordinator,
) -> usize {
    launch_queue(data_dir).map_or(0, |queue| deliver_queued_in(&queue, first, coordinator))
}

pub(crate) fn deliver_queued_in(
    queue: &Path,
    first: Option<&str>,
    coordinator: &crate::coordinator::AppCoordinator,
) -> usize {
    let records = &coordinator.queued_records;
    let _one_delivery = records.one_delivery();
    let mut count = 0;
    let quitting = || coordinator.is_shutting_down();
    let is_opening = |file: &Path| records.is_opening(file);
    platform::take_queued_each(queue, first, quitting, is_opening, |record| {
        if record.urls.is_empty() {
            finish_queued(&record.file);
        } else {
            count += record.urls.len();
            coordinator.queue_record(record);
        }
    });
    if count > 0 {
        log::info!("opening {count} links another launch left while this one was starting");
        ardia_telemetry::counts::add(QUEUED_LINKS, count as u64);
    }
    count
}

#[derive(Debug)]
pub struct InstanceLock {
    file: File,
    path: PathBuf,
}

impl InstanceLock {
    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for InstanceLock {
    fn drop(&mut self) {
        let _ = self.file.unlock();
    }
}

#[derive(Debug)]
pub enum Claim {
    Ours(InstanceLock),
    Taken { pid: Option<u32> },
}

pub fn claim(data_dir: &Path) -> io::Result<Claim> {
    crate::private_folder::ensure(data_dir)?;
    let path = data_dir.join(LOCK_FILE);
    let mut file = platform::open_lock_file(&path)?;
    let meta = file.metadata()?;
    if !meta.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!(
                "{} isn't a regular file, so it can't be the lock",
                path.display()
            ),
        ));
    }
    platform::verify_lock_metadata(&path, &meta)?;
    match file.try_lock() {
        Ok(()) => {
            file.set_len(0)?;
            file.seek(SeekFrom::Start(0))?;
            writeln!(file, "{}", std::process::id())?;
            file.flush()?;
            platform::record_lock_pid(&path);
            Ok(Claim::Ours(InstanceLock { file, path }))
        }
        Err(TryLockError::WouldBlock) => Ok(Claim::Taken {
            pid: platform::read_lock_pid(&path, &mut file),
        }),
        Err(TryLockError::Error(problem)) => Err(problem),
    }
}

fn launch_activation(background: bool, env: impl Fn(&str) -> Option<String>) -> LinkActivation {
    if background {
        return LinkActivation::Background;
    }
    ["XDG_ACTIVATION_TOKEN", "DESKTOP_STARTUP_ID"]
        .into_iter()
        .filter_map(env)
        .find(|token| LinkActivation::valid_token(token))
        .map_or(LinkActivation::Normal, LinkActivation::Token)
}

pub fn hand_off(config: &mut LaunchConfig, pid: Option<u32>) -> i32 {
    let queue = launch_queue(&config.data_dir);
    hand_off_with(config, pid, HAND_OFF_WAIT, queue.as_deref())
}

pub fn hand_off_with(
    config: &mut LaunchConfig,
    pid: Option<u32>,
    wait: Duration,
    queue: Option<&Path>,
) -> i32 {
    let who = pid.map_or_else(
        || "Another Ardia".to_owned(),
        |pid| format!("Another Ardia (pid {pid})"),
    );
    let folder = config.data_dir.display();
    if config.startup.ipc {
        #[cfg(unix)]
        if OsKind::current().is_mac()
            && let Some(window) = crate::launch_open::launch_window_switch(&config.switches)
        {
            return forward_window(config, window, wait, queue, &who).unwrap_or_else(|message| {
                eprintln!("{message}");
                1
            });
        }
        let asked = config.open_urls.len();
        let mut deliveries = vec![LinkDelivery::Pending; asked];
        let activation = if OsKind::current().is_linux() {
            launch_activation(
                config.background || config.switches.iter().any(|s| s == "--open-in-background"),
                |key| std::env::var(key).ok(),
            )
        } else {
            LinkActivation::Normal
        };
        let result = platform::forward_recording(
            &config.socket_path(),
            &config.open_urls,
            &mut deliveries,
            wait,
            activation,
        );
        let accepted = accepted_links(&deliveries);
        platform::after_forward(&mut config.open_urls, &deliveries);
        match result {
            Ok(()) if accepted == asked => {
                match accepted {
                    0 => println!("{who} is already running with {folder}."),
                    1 => println!("{who} is running with {folder}, so it opened the link."),
                    _ => {
                        println!(
                            "{who} is running with {folder}, so it opened the {accepted} links."
                        )
                    }
                }
                return 0;
            }
            Ok(()) => {
                eprintln!(
                    "{who} is running with {folder}, but it accepted only {accepted} of {asked} links."
                );
                return 1;
            }
            Err(problem) => {
                log::warn!("the running Ardia didn't answer: {problem}");
                if let Some(code) = platform::leave_for_later(config, queue, &who) {
                    return code;
                }
            }
        }
    }
    eprintln!("{who} is already using {folder}. Quit it first, or pass --data-dir to run another.");
    1
}

pub fn forward_lines(
    reader: &mut impl io::BufRead,
    writer: &mut impl Write,
    urls: &[String],
) -> usize {
    let mut deliveries = vec![LinkDelivery::Pending; urls.len()];
    forward_lines_before(
        reader,
        writer,
        urls,
        &mut deliveries,
        LinkActivation::Normal,
        || true,
    );
    accepted_links(&deliveries)
}

fn accepted_links(deliveries: &[LinkDelivery]) -> usize {
    deliveries
        .iter()
        .filter(|delivery| **delivery == LinkDelivery::Opened)
        .count()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum LinkDelivery {
    Pending,
    Written,
    Opened,
}

enum LinkReply {
    Opened,
    Refused,
    Full,
    Unsent,
}

fn send_link(
    reader: &mut impl io::BufRead,
    writer: &mut impl Write,
    id: usize,
    url: &str,
    delivery: &mut LinkDelivery,
    activation: LinkActivation,
) -> io::Result<LinkReply> {
    use std::io::BufRead;

    use serde_json::{Value, json};

    let mut request = json!({ "id": id, "method": "open_url", "params": { "url": url } });
    match activation {
        LinkActivation::Token(token) => request["activationToken"] = Value::String(token),
        LinkActivation::Background => request["focus"] = Value::Bool(false),
        LinkActivation::Normal => {}
    }
    let frame = format!("{request}\n");
    if let Err(problem) = writer.write_all(frame.as_bytes()) {
        return if pipe_disconnected(&problem) {
            Ok(LinkReply::Unsent)
        } else {
            Err(problem)
        };
    }
    *delivery = LinkDelivery::Written;
    writer.flush()?;
    let mut line = String::new();
    let limit = crate::ipc::wire::MAX_LINE as u64;
    if reader.take(limit).read_line(&mut line)? == 0 {
        return Err(io::Error::new(
            io::ErrorKind::UnexpectedEof,
            "the running Ardia hung up",
        ));
    }
    if !line.ends_with('\n') {
        return Err(io::Error::new(
            io::ErrorKind::UnexpectedEof,
            "the running Ardia sent an incomplete reply",
        ));
    }
    let reply: Value = serde_json::from_str(&line)
        .map_err(|problem| io::Error::new(io::ErrorKind::InvalidData, problem))?;
    let answer_id = reply.get("id");
    let matches_request = answer_id.and_then(Value::as_u64) == Some(id as u64);
    let result = reply.get("result");
    let error = reply.get("error");
    if matches_request
        && error.is_none()
        && result.is_some_and(|result| result.get("opened").and_then(Value::as_bool) == Some(true))
    {
        return Ok(LinkReply::Opened);
    }
    let refusal = answer_id.is_some_and(Value::is_null) && result.is_none();
    let Some(error) = error.filter(|_| result.is_none() && (matches_request || refusal)) else {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "the running Ardia sent an invalid reply",
        ));
    };
    if refusal && error.get("code").and_then(Value::as_str) == Some("busy") {
        return Ok(LinkReply::Full);
    }
    let message = error
        .get("message")
        .and_then(Value::as_str)
        .unwrap_or("the running Ardia refused");
    log::warn!("a link didn't open in the running Ardia: {message}");
    Ok(LinkReply::Refused)
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum LinkAttempt {
    Done,
    Full,
    Unsent,
}

fn pipe_disconnected(problem: &io::Error) -> bool {
    platform::is_pipe_disconnected_os(problem)
        || matches!(
            problem.kind(),
            io::ErrorKind::UnexpectedEof
                | io::ErrorKind::BrokenPipe
                | io::ErrorKind::ConnectionAborted
                | io::ErrorKind::ConnectionReset
        )
}

pub(super) fn forward_lines_before(
    reader: &mut impl io::BufRead,
    writer: &mut impl Write,
    urls: &[String],
    deliveries: &mut [LinkDelivery],
    mut activation: LinkActivation,
    mut begin: impl FnMut() -> bool,
) -> LinkAttempt {
    for (index, (url, delivery)) in urls.iter().zip(deliveries).enumerate() {
        if *delivery != LinkDelivery::Pending {
            continue;
        }
        if !begin() {
            break;
        }
        match send_link(
            reader,
            writer,
            index,
            url,
            delivery,
            activation.take_for_link(),
        ) {
            Ok(LinkReply::Opened) => *delivery = LinkDelivery::Opened,
            Ok(LinkReply::Refused) => {}
            Ok(LinkReply::Full) => {
                *delivery = LinkDelivery::Pending;
                return LinkAttempt::Full;
            }
            Ok(LinkReply::Unsent) => return LinkAttempt::Unsent,
            Err(problem) => {
                log::warn!("a link didn't open in the running Ardia: {problem}");
                break;
            }
        }
    }
    LinkAttempt::Done
}

pub fn forward(socket: &Path, urls: &[String], wait: Duration) -> io::Result<usize> {
    let mut deliveries = vec![LinkDelivery::Pending; urls.len()];
    platform::forward_recording(socket, urls, &mut deliveries, wait, LinkActivation::Normal)?;
    Ok(accepted_links(&deliveries))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_launch_prefers_a_bounded_xdg_token_and_skips_hidden_launches() {
        let read = |xdg: &str, legacy: &str, hidden| {
            launch_activation(hidden, |name| match name {
                "XDG_ACTIVATION_TOKEN" => Some(xdg.into()),
                "DESKTOP_STARTUP_ID" => Some(legacy.into()),
                _ => None,
            })
        };
        assert_eq!(
            read("abc-123", "other", false),
            LinkActivation::Token("abc-123".into())
        );
        for invalid in ["", "a b", "a\n", "bad\0", "é", &"x".repeat(1025)] {
            assert_eq!(
                read(invalid, "id_TIME1", false),
                LinkActivation::Token("id_TIME1".into())
            );
            assert_eq!(read(invalid, invalid, false), LinkActivation::Normal);
        }
        assert_eq!(read("abc", "other", true), LinkActivation::Background);
    }

    #[test]
    fn a_token_crosses_the_socket_once_without_changing_legacy_params() {
        let mut reader = io::Cursor::new(
            b"{\"id\":0,\"result\":{\"opened\":true}}\n{\"id\":1,\"result\":{\"opened\":true}}\n",
        );
        let mut written = Vec::new();
        let mut deliveries = [LinkDelivery::Pending; 2];
        let activation = LinkActivation::Token("a-123".into());
        forward_lines_before(
            &mut reader,
            &mut written,
            &["https://a/".into(), "https://b/".into()],
            &mut deliveries,
            activation.clone(),
            || true,
        );
        assert_eq!(deliveries, [LinkDelivery::Opened; 2]);
        let mut requests = written
            .split(|b| *b == b'\n')
            .map(|line| crate::control_protocol::parse_request(line).unwrap());
        let first = requests.next().unwrap();
        assert_eq!(first.params, serde_json::json!({"url":"https://a/"}));
        let expected = if OsKind::current().is_linux() {
            activation
        } else {
            LinkActivation::Normal
        };
        assert_eq!(first.activation, expected);
        assert_eq!(requests.next().unwrap().activation, LinkActivation::Normal);
    }

    #[test]
    fn a_handoff_only_retries_disconnects_before_a_complete_write() {
        struct ClosedWriter;

        impl Write for ClosedWriter {
            fn write(&mut self, _: &[u8]) -> io::Result<usize> {
                Err(io::ErrorKind::BrokenPipe.into())
            }

            fn flush(&mut self) -> io::Result<()> {
                Ok(())
            }
        }

        let urls = ["https://example.com/".into()];
        let mut deliveries = [LinkDelivery::Pending];
        assert_eq!(
            forward_lines_before(
                &mut io::Cursor::new([]),
                &mut ClosedWriter,
                &urls,
                &mut deliveries,
                LinkActivation::Normal,
                || true,
            ),
            LinkAttempt::Unsent
        );
        assert_eq!(deliveries, [LinkDelivery::Pending]);
        for reply in [b"".as_slice(), br#"{"id":null,"error":{"code":"busy"}"#] {
            let mut written = Vec::new();
            let mut deliveries = [LinkDelivery::Pending];
            assert_eq!(
                forward_lines_before(
                    &mut io::Cursor::new(reply),
                    &mut written,
                    &urls,
                    &mut deliveries,
                    LinkActivation::Normal,
                    || true,
                ),
                LinkAttempt::Done
            );
            assert!(written.ends_with(b"\n"));
            assert_eq!(deliveries, [LinkDelivery::Written]);
        }
    }

    #[test]
    fn a_capacity_refusal_leaves_the_link_pending() {
        let mut deliveries = [LinkDelivery::Pending];
        let reply = b"{\"id\":null,\"error\":{\"code\":\"busy\"}}\n";
        assert_eq!(
            forward_lines_before(
                &mut io::Cursor::new(reply),
                &mut Vec::new(),
                &["https://example.com/".into()],
                &mut deliveries,
                LinkActivation::Normal,
                || true,
            ),
            LinkAttempt::Full
        );
        assert_eq!(deliveries, [LinkDelivery::Pending]);
    }

    #[test]
    fn the_hand_off_asks_for_each_link_and_counts_what_opened() {
        let replies = [
            serde_json::json!({ "id": 0, "result": { "opened": true } }).to_string(),
            serde_json::json!({ "id": 1, "error": { "code": "refused", "message": "nope" } })
                .to_string(),
            serde_json::json!({
                "id": 2,
                "error": { "code": "busy", "message": crate::control_protocol::NO_ANSWER_IN_TIME }
            })
            .to_string(),
        ]
        .join("\n")
            + "\n";
        let mut reader = io::Cursor::new(replies.into_bytes());
        let mut written = Vec::new();
        let urls = [
            "https://a.example/".to_owned(),
            "https://b.example/".to_owned(),
            "https://c.example/".to_owned(),
        ];
        assert_eq!(forward_lines(&mut reader, &mut written, &urls), 1);
        let asked: Vec<serde_json::Value> = String::from_utf8(written)
            .unwrap()
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect();
        assert_eq!(asked.len(), 3);
        assert!(asked.iter().all(|a| a["method"] == "open_url"));
        assert_eq!(asked[2]["params"]["url"], "https://c.example/");
        let mut hung_up = io::Cursor::new(Vec::new());
        assert_eq!(forward_lines(&mut hung_up, &mut Vec::new(), &urls[..1]), 0);
    }

    #[test]
    fn hand_off_requires_an_answer_for_the_link_it_sent() {
        let urls = ["https://a.example/".to_owned()];
        for reply in [
            "{}",
            r#"{"id":0}"#,
            r#"{"id":1,"result":{}}"#,
            r#"{"id":null,"result":{}}"#,
            r#"{"id":0,"result":{},"error":{}}"#,
            r#"{"id":0,"result":false}"#,
            r#"{"id":0,"result":{"opened":false}}"#,
        ] {
            assert_eq!(
                forward_lines(
                    &mut io::Cursor::new(format!("{reply}\n")),
                    &mut Vec::new(),
                    &urls
                ),
                0,
                "{reply}"
            );
        }
        let unterminated = r#"{"id":0,"result":{"opened":true}}"#;
        assert_eq!(
            forward_lines(&mut io::Cursor::new(unterminated), &mut Vec::new(), &urls),
            0
        );
    }

    #[test]
    fn one_instance_holds_a_data_folder() {
        let dir = tempfile::tempdir().unwrap();
        let first = match claim(dir.path()).unwrap() {
            Claim::Ours(lock) => lock,
            Claim::Taken { .. } => panic!("an empty folder is free"),
        };
        assert_eq!(first.path(), dir.path().join(LOCK_FILE));
        match claim(dir.path()).unwrap() {
            Claim::Taken { pid } => assert_eq!(pid, Some(std::process::id())),
            Claim::Ours(_) => panic!("a second instance can't share the folder"),
        }
        drop(first);
        assert!(
            matches!(claim(dir.path()).unwrap(), Claim::Ours(_)),
            "the folder frees up on exit"
        );
    }

    #[test]
    fn the_folder_frees_up_while_a_spawned_child_still_holds_a_copy_of_the_lock() {
        let dir = tempfile::tempdir().unwrap();
        let Claim::Ours(first) = claim(dir.path()).unwrap() else {
            panic!("an empty folder is free");
        };
        let spawned_child_copy = first.file.try_clone().unwrap();
        drop(first);
        assert!(
            matches!(claim(dir.path()).unwrap(), Claim::Ours(_)),
            "the folder frees up on exit even while a forked child hasn't exec'd yet"
        );
        drop(spawned_child_copy);
    }
}
