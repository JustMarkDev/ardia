use std::io::{BufRead, Write};
use std::net::TcpListener;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use flate2::Compression;
use flate2::write::GzEncoder;

use super::archive::BLOCK;
use super::*;
use crate::plugins::folders::PinEntry;

pub struct Entry<'a> {
    pub path: &'a str,
    pub body: &'a [u8],
    pub mode: u32,
    pub kind: u8,
}

pub fn file<'a>(path: &'a str, body: &'a [u8]) -> Entry<'a> {
    Entry {
        path,
        body,
        mode: 0o644,
        kind: b'0',
    }
}

fn octal_field(field: &mut [u8], value: u64) {
    let text = format!("{value:0width$o}", width = field.len() - 1);
    field[..text.len()].copy_from_slice(text.as_bytes());
}

pub fn tar(entries: &[Entry]) -> Vec<u8> {
    let mut out = Vec::new();
    for entry in entries {
        let mut raw = [0u8; BLOCK];
        raw[..entry.path.len()].copy_from_slice(entry.path.as_bytes());
        octal_field(&mut raw[100..108], u64::from(entry.mode));
        octal_field(&mut raw[108..116], 0);
        octal_field(&mut raw[116..124], 0);
        octal_field(&mut raw[124..136], entry.body.len() as u64);
        octal_field(&mut raw[136..148], 0);
        raw[156] = entry.kind;
        raw[257..263].copy_from_slice(b"ustar\0");
        raw[263..265].copy_from_slice(b"00");
        raw[148..156].copy_from_slice(b"        ");
        let sum: u64 = raw.iter().map(|b| u64::from(*b)).sum();
        let text = format!("{sum:06o}\0 ");
        raw[148..156].copy_from_slice(text.as_bytes());
        out.extend_from_slice(&raw);
        out.extend_from_slice(entry.body);
        out.resize(out.len().div_ceil(BLOCK) * BLOCK, 0);
    }
    out.extend_from_slice(&[0u8; BLOCK * 2]);
    out
}

pub fn gz(bytes: &[u8]) -> Vec<u8> {
    let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
    encoder.write_all(bytes).unwrap();
    encoder.finish().unwrap()
}

pub fn sha(bytes: &[u8]) -> String {
    hex(&Sha256::digest(bytes))
}

pub fn manifest(name: &str, version: &str, programs: &str) -> String {
    format!(
        r#"{{"manifest":2,"name":"{name}","title":"Kit","description":"A kit.","version":"{version}","official":true{programs}}}"#
    )
}

pub fn good_archive(name: &str) -> Vec<u8> {
    let text = manifest(name, "1.0.0", "");
    let manifest_path = format!("{name}/plugin.json");
    let tool_path = format!("{name}/bin/tool");
    gz(&tar(&[
        Entry {
            path: &format!("{name}/"),
            body: b"",
            mode: 0o755,
            kind: b'5',
        },
        file(&manifest_path, text.as_bytes()),
        Entry {
            path: &tool_path,
            body: b"#!/bin/sh\necho hi\n",
            mode: 0o755,
            kind: b'0',
        },
    ]))
}

pub fn pin_entry(name: &str, archive: &[u8]) -> PinEntry {
    PinEntry {
        name: name.to_owned(),
        title: "Kit".into(),
        icon: "shippingbox".into(),
        version: "1.0.0".into(),
        sha256: sha(archive),
        trusted: Vec::new(),
        preselected: true,
        blurb: "Tools.".into(),
        file: Some(format!("{name}.tar.gz")),
        url: Some(format!("https://example.invalid/{name}.tar.gz")),
        reserved_programs: vec!["kit".into()],
        example: None,
        legacy_install: None,
        v3: false,
    }
}

struct NoNetwork;

impl Download for NoNetwork {
    fn download(
        &self,
        _: &str,
        _: &Path,
        _: &Arc<AtomicBool>,
        _: &mut dyn FnMut(u64, u64),
        _: &Limits,
    ) -> Result<(), FetchFailure> {
        Err(failed(
            FetchCode::Offline,
            FetchCause::Network,
            "no network in tests",
        ))
    }
}

pub fn fetch_from(dir: &Path, entry: &PinEntry, archive: &[u8]) -> Result<Fetched, FetchFailure> {
    let source = dir.join("source");
    std::fs::create_dir_all(&source).unwrap();
    std::fs::write(source.join(entry.file.as_deref().unwrap()), archive).unwrap();
    let store = Store::new(dir.join("OfficialPlugins"));
    fetch(
        entry,
        std::slice::from_ref(entry),
        &store,
        Some(&source),
        &NoNetwork,
        &Arc::new(AtomicBool::new(false)),
        &mut |_, _| {},
    )
}

#[test]
fn a_pinned_archive_unpacks_seals_publishes_and_activates() {
    let dir = tempfile::tempdir().unwrap();
    let archive = good_archive("kit");
    let entry = pin_entry("kit", &archive);
    let fetched = fetch_from(dir.path(), &entry, &archive).unwrap();
    assert!(!fetched.reused);
    assert!(fetched.manifest.contains("\"official\":true"));
    let store = Store::new(dir.path().join("OfficialPlugins"));
    assert_eq!(fetched.copy, store.copy_path("kit", &entry.sha256));
    assert!(is_sealed(&fetched.copy));
    let tool = std::fs::metadata(fetched.copy.join("bin/tool")).unwrap();
    assert_eq!(tool.mode() & 0o777, 0o555);
    assert_eq!(
        std::fs::metadata(store.archive_path("kit", &entry.sha256))
            .unwrap()
            .mode()
            & 0o777,
        0o444
    );
    assert_eq!(store.copy("kit", &entry.sha256), Some(fetched.copy.clone()));
    let again = fetch_from(dir.path(), &entry, &archive).unwrap();
    assert!(again.reused);
    assert_eq!(store.active_sha("kit"), None);
    assert!(store.activate("kit", &entry.sha256));
    assert_eq!(store.active_sha("kit"), Some(entry.sha256));
    let leftovers: Vec<String> = std::fs::read_dir(store.plugin_folder("kit"))
        .unwrap()
        .filter_map(|e| e.ok()?.file_name().into_string().ok())
        .filter(|n| n.starts_with(".fetch-") || n.starts_with(".stage-"))
        .collect();
    assert!(leftovers.is_empty(), "{leftovers:?}");
    discard(&fetched.copy);
    assert!(!fetched.copy.exists());
}

#[test]
fn a_changed_copy_is_no_longer_trusted() {
    let dir = tempfile::tempdir().unwrap();
    let archive = good_archive("kit");
    let entry = pin_entry("kit", &archive);
    let fetched = fetch_from(dir.path(), &entry, &archive).unwrap();
    let store = Store::new(dir.path().join("OfficialPlugins"));
    let tool = fetched.copy.join("bin");
    std::fs::set_permissions(&tool, std::fs::Permissions::from_mode(0o755)).unwrap();
    std::fs::set_permissions(tool.join("tool"), std::fs::Permissions::from_mode(0o755)).unwrap();
    std::fs::write(tool.join("tool"), b"#!/bin/sh\necho changed\n").unwrap();
    seal(&fetched.copy);
    assert_eq!(store.copy("kit", &entry.sha256), None);
    assert!(!store.activate("kit", &entry.sha256));
}

fn refused(archive: Vec<u8>, entry: Option<PinEntry>) -> FetchFailure {
    let dir = tempfile::tempdir().unwrap();
    let entry = entry.unwrap_or_else(|| pin_entry("kit", &archive));
    let failure = fetch_from(dir.path(), &entry, &archive)
        .err()
        .expect("refused");
    let store = Store::new(dir.path().join("OfficialPlugins"));
    assert!(!store.copy_path("kit", &entry.sha256).exists());
    failure
}

#[test]
fn hostile_and_wrong_archives_are_refused() {
    let archive = good_archive("kit");
    let mut other = pin_entry("kit", &archive);
    other.sha256 = "0".repeat(64);
    let failure = refused(archive, Some(other));
    assert_eq!(failure.code, FetchCode::Verify);
    assert_eq!(failure.cause_count(), Some("official_fetch_cause_mismatch"));
    assert!(
        failure.detail.contains("doesn't match"),
        "{}",
        failure.detail
    );

    let text = manifest("kit", "1.0.0", "");
    let cases: Vec<(Vec<u8>, &str)> =
        vec![
        (
            gz(&tar(&[
                file("kit/plugin.json", text.as_bytes()),
                file("kit/../escape", b"x"),
            ])),
            "isn't inside",
        ),
        (
            gz(&tar(&[
                file("kit/plugin.json", text.as_bytes()),
                Entry {
                    path: "kit/link",
                    body: b"",
                    mode: 0o777,
                    kind: b'2',
                },
            ])),
            "a link or a special file",
        ),
        (gz(&tar(&[file("kit/other.txt", b"x")])), "has no kit/plugin.json"),
        (
            gz(&tar(&[
                file("kit/plugin.json", text.as_bytes()),
                file("kit/plugin.json", text.as_bytes()),
            ])),
            "twice",
        ),
        (
            gz(&tar(&[
                file("kit/plugin.json", text.as_bytes()),
                file("kit/.leases", b"x"),
            ])),
            "keeps for itself",
        ),
        (
            gz(&tar(&[
                file("kit/plugin.json", text.as_bytes()),
                file("kit/a/__pycache__/x.pyc", b"x"),
            ])),
            "keeps for itself",
        ),
        (
            gz(&tar(&[file("kit/plugin.json", manifest("kit", "2.0.0", "").as_bytes())])),
            "isn't version 1.0.0",
        ),
        (
            gz(&tar(&[file("kit/plugin.json", manifest("other", "1.0.0", "").as_bytes())])),
            "isn't the kit plugin",
        ),
        (
            gz(&tar(&[file(
                "kit/plugin.json",
                manifest(
                    "kit",
                    "1.0.0",
                    r#","contributes":{"programs":[{"name":"git","path":"bin/git","claim":true}]}"#,
                )
                .as_bytes(),
            )])),
            "it claims git",
        ),
        (b"not a gzip file at all".to_vec(), "isn't a gzip file"),
        (
            {
                let mut bytes = good_archive("kit");
                bytes.extend_from_slice(b"trailing");
                bytes
            },
            "data after its archive",
        ),
        (
            {
                let bytes = good_archive("kit");
                bytes[..bytes.len() - 12].to_vec()
            },
            "",
        ),
    ];
    for (archive, needle) in cases {
        let failure = refused(archive, None);
        assert_eq!(failure.code, FetchCode::Verify, "{}", failure.detail);
        assert_eq!(failure.cause, FetchCause::Unpack, "{}", failure.detail);
        assert!(
            failure.detail.contains(needle),
            "{needle}: {}",
            failure.detail
        );
    }
}

#[test]
fn expansion_limits_stop_bombs() {
    let dir = tempfile::tempdir().unwrap();
    let text = manifest("kit", "1.0.0", "");
    let zeros = vec![0u8; 3 << 20];
    let archive = gz(&tar(&[
        file("kit/plugin.json", text.as_bytes()),
        file("kit/zeros", &zeros),
    ]));
    let entry = pin_entry("kit", &archive);
    let archive_path = dir.path().join("kit.tar.gz");
    std::fs::write(&archive_path, &archive).unwrap();
    let mut store = Store::new(dir.path().join("OfficialPlugins"));
    store.limits.ratio_floor = 1 << 20;
    let scratch = store.make_scratch("kit", ".fetch-").unwrap();
    let failure = verify_and_publish(
        &entry,
        std::slice::from_ref(&entry),
        &archive_path,
        &scratch,
        &store,
    )
    .err()
    .unwrap();
    assert_eq!(failure.code, FetchCode::Verify);
    assert!(
        failure.detail.contains("times its size"),
        "{}",
        failure.detail
    );
    store.limits = Limits {
        expanded: 1 << 20,
        ..Limits::default()
    };
    let failure = verify_and_publish(
        &entry,
        std::slice::from_ref(&entry),
        &archive_path,
        &scratch,
        &store,
    )
    .err()
    .unwrap();
    assert!(
        failure.detail.contains("more than 1 MB"),
        "{}",
        failure.detail
    );
    store.limits = Limits {
        entries: 1,
        ..Limits::default()
    };
    let failure = verify_and_publish(
        &entry,
        std::slice::from_ref(&entry),
        &archive_path,
        &scratch,
        &store,
    )
    .err()
    .unwrap();
    assert!(
        failure.detail.contains("more than 1 entries"),
        "{}",
        failure.detail
    );
}

#[test]
fn a_missing_local_file_or_pin_is_reported() {
    let dir = tempfile::tempdir().unwrap();
    let archive = good_archive("kit");
    let entry = pin_entry("kit", &archive);
    let store = Store::new(dir.path().join("OfficialPlugins"));
    let failure = fetch(
        &entry,
        std::slice::from_ref(&entry),
        &store,
        Some(&dir.path().join("empty")),
        &NoNetwork,
        &Arc::new(AtomicBool::new(false)),
        &mut |_, _| {},
    )
    .err()
    .unwrap();
    assert_eq!(failure.code, FetchCode::Offline);
    assert_eq!(failure.cause_count(), Some("official_fetch_cause_network"));
    let mut unpinned = entry;
    unpinned.url = None;
    let failure = fetch(
        &unpinned,
        std::slice::from_ref(&unpinned),
        &store,
        None,
        &NoNetwork,
        &Arc::new(AtomicBool::new(false)),
        &mut |_, _| {},
    )
    .err()
    .unwrap();
    assert_eq!(failure.code, FetchCode::Unsupported);
    assert_eq!(
        failure.code.reason(),
        "Not available in this version of Ardia."
    );
    assert_eq!(failure.cause_count(), Some("official_fetch_cause_other"));
}

#[test]
fn a_failed_fetch_names_why_and_a_cancelled_one_names_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let archive = good_archive("kit");
    let entry = pin_entry("kit", &archive);
    let source = dir.path().join("source");
    std::fs::create_dir_all(&source).unwrap();
    let file = source.join(entry.file.as_deref().unwrap());
    std::fs::write(&file, &archive).unwrap();
    let run = |root: &str, cancel: bool| {
        fetch(
            &entry,
            std::slice::from_ref(&entry),
            &Store::new(dir.path().join(root)),
            Some(&source),
            &NoNetwork,
            &Arc::new(AtomicBool::new(cancel)),
            &mut |_, _| {},
        )
        .err()
        .unwrap()
    };
    let cancelled = run("OfficialPlugins", true);
    assert_eq!(cancelled.code, FetchCode::Cancelled);
    assert_eq!(cancelled.cause_count(), None);

    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o000)).unwrap();
    let unreadable = run("OfficialPlugins", false);
    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o644)).unwrap();
    assert_eq!(unreadable.code, FetchCode::Failed, "{}", unreadable.detail);
    assert_eq!(
        unreadable.cause_count(),
        Some("official_fetch_cause_permission"),
        "{}",
        unreadable.detail
    );

    let plugins = dir.path().join("Blocked");
    std::fs::create_dir_all(&plugins).unwrap();
    std::fs::write(plugins.join("kit"), b"not a folder").unwrap();
    let blocked = run("Blocked", false);
    assert_eq!(blocked.code, FetchCode::Failed, "{}", blocked.detail);
    assert_eq!(
        blocked.cause_count(),
        Some("official_fetch_cause_folder"),
        "{}",
        blocked.detail
    );
}

#[test]
fn file_errors_are_sorted_like_the_old_app() {
    let of = |code: i32| FetchCause::of_errno(code);
    assert_eq!(of(libc::EACCES), FetchCause::Permission);
    assert_eq!(of(libc::EPERM), FetchCause::Permission);
    assert_eq!(of(libc::ENOSPC), FetchCause::Disk);
    assert_eq!(of(libc::EDQUOT), FetchCause::Disk);
    assert_eq!(of(libc::EROFS), FetchCause::Disk);
    for code in [
        libc::EXDEV,
        libc::ENOTDIR,
        libc::ELOOP,
        libc::EEXIST,
        libc::ENOTEMPTY,
    ] {
        assert_eq!(of(code), FetchCause::Folder);
    }
    assert_eq!(of(libc::EIO), FetchCause::Io);
    assert_eq!(
        FetchCause::of_file(&std::io::Error::other("odd")),
        FetchCause::Io
    );
}

#[test]
fn transfer_errors_are_sorted_by_kind_not_by_their_words() {
    let timed_out = std::io::Error::from(std::io::ErrorKind::TimedOut);
    assert_eq!(FetchCause::of_transfer(&timed_out), FetchCause::Timeout);
    let wrapped = std::io::Error::other(std::io::Error::from(std::io::ErrorKind::TimedOut));
    assert_eq!(FetchCause::of_transfer(&wrapped), FetchCause::Timeout);
    let worded = std::io::Error::other("the operation timed out");
    assert_eq!(FetchCause::of_transfer(&worded), FetchCause::Network);
    let refused = std::io::Error::from(std::io::ErrorKind::ConnectionRefused);
    assert_eq!(FetchCause::of_transfer(&refused), FetchCause::Network);
    let chained = anyhow::Error::new(std::io::Error::from(std::io::ErrorKind::TimedOut))
        .context("the request failed");
    assert_eq!(
        FetchCause::of_transfer(chained.as_ref()),
        FetchCause::Timeout
    );
}

#[test]
fn a_reqwest_timeout_is_a_timeout_and_a_refused_connection_is_network() {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("runtime");
    let _inside = runtime.enter();
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("listener");
    let silent = listener.local_addr().expect("address");
    let closed = {
        let spare = std::net::TcpListener::bind("127.0.0.1:0").expect("spare");
        spare.local_addr().expect("address")
    };
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_millis(200))
        .build()
        .expect("client");
    let timed_out = runtime
        .block_on(client.get(format!("http://{silent}/")).send())
        .expect_err("nothing answers");
    assert_eq!(FetchCause::of_transfer(&timed_out), FetchCause::Timeout);
    let refused = runtime
        .block_on(client.get(format!("http://{closed}/")).send())
        .expect_err("nothing listens");
    assert_eq!(FetchCause::of_transfer(&refused), FetchCause::Network);
    drop(listener);
}

#[test]
fn the_instance_source_reads_from_ardia_instance() {
    assert_eq!(
        instance_source("cliHome=/a,officialPluginsFrom=/tmp/x,y,syncFolder=/s"),
        Some(PathBuf::from("/tmp/x,y"))
    );
    assert_eq!(
        instance_source("officialPluginsFrom=file:///tmp/src"),
        Some(PathBuf::from("/tmp/src"))
    );
    assert_eq!(instance_source("cliHome=/a"), None);
    assert_eq!(instance_source("officialPluginsFrom="), None);
}

type Reply = Box<dyn FnOnce(&mut std::net::TcpStream) + Send>;
type Downloaded = (Result<(), FetchFailure>, Vec<u8>, Vec<(u64, u64)>);

fn serve(replies: Vec<Reply>) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    std::thread::spawn(move || {
        for reply in replies {
            let Ok((mut stream, _)) = listener.accept() else {
                return;
            };
            let mut reader = std::io::BufReader::new(stream.try_clone().unwrap());
            let mut line = String::new();
            while reader.read_line(&mut line).is_ok_and(|n| n > 2) {
                line.clear();
            }
            reply(&mut stream);
        }
    });
    format!("http://{address}")
}

fn download(url: &str, cancel: &Arc<AtomicBool>) -> Downloaded {
    let dir = tempfile::tempdir().unwrap();
    let to = dir.path().join("file");
    let mut seen = Vec::new();
    let result = HttpDownload.download(
        url,
        &to,
        cancel,
        &mut |received, total| seen.push((received, total)),
        &Limits::default(),
    );
    (result, std::fs::read(&to).unwrap_or_default(), seen)
}

#[test]
fn http_downloads_report_progress_refuse_plain_redirects_and_cancel() {
    let body = vec![7u8; 3 << 20];
    let sent = body.clone();
    let base = serve(vec![Box::new(move |stream| {
        let _ = write!(
            stream,
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            sent.len()
        );
        let _ = stream.write_all(&sent);
    })]);
    let (result, got, seen) = download(&format!("{base}/a"), &Arc::new(AtomicBool::new(false)));
    assert_eq!(result, Ok(()));
    assert_eq!(got, body);
    assert!(!seen.is_empty());
    assert!(seen.iter().all(|(_, total)| *total == body.len() as u64));

    let base = serve(vec![Box::new(|stream| {
        let _ = stream.write_all(
            b"HTTP/1.1 302 Found\r\nLocation: http://example.invalid/x\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
        );
    })]);
    let (result, got, _) = download(&format!("{base}/b"), &Arc::new(AtomicBool::new(false)));
    let failure = result.err().unwrap();
    assert_eq!(failure.code, FetchCode::Failed);
    assert_eq!(failure.detail, "the server answered 302");
    assert_eq!(failure.cause_count(), Some("official_fetch_cause_server"));
    assert!(got.is_empty());

    let base = serve(vec![Box::new(|stream| {
        let _ = stream
            .write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
    })]);
    let (result, _, _) = download(&format!("{base}/c"), &Arc::new(AtomicBool::new(false)));
    assert_eq!(result.err().unwrap().detail, "the server answered 404");

    let base = serve(vec![Box::new(|stream| {
        let _ = stream.write_all(
            b"HTTP/1.1 200 OK\r\nContent-Length: 1000000\r\nConnection: close\r\n\r\nstart",
        );
        std::thread::sleep(Duration::from_secs(5));
    })]);
    let cancel = Arc::new(AtomicBool::new(false));
    let flag = cancel.clone();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(300));
        flag.store(true, Ordering::SeqCst);
    });
    let started = Instant::now();
    let (result, got, _) = download(&format!("{base}/d"), &cancel);
    let failure = result.err().unwrap();
    assert_eq!(failure.code, FetchCode::Cancelled);
    assert_eq!(failure.cause_count(), None);
    assert!(started.elapsed() < Duration::from_secs(3));
    assert!(got.is_empty());
}

#[test]
fn a_tree_only_check_never_vouches_for_a_replaced_archive() {
    let dir = tempfile::tempdir().unwrap();
    let archive = good_archive("kit");
    let entry = pin_entry("kit", &archive);
    fetch_from(dir.path(), &entry, &archive).unwrap();
    let store = Store::new(dir.path().join("OfficialPlugins"));
    assert!(store.verified_copy("kit", &entry.sha256, true).is_ok());
    let kept = store.archive_path("kit", &entry.sha256);
    std::fs::set_permissions(&kept, std::fs::Permissions::from_mode(0o644)).unwrap();
    let mut swapped = std::fs::read(&kept).unwrap();
    swapped.extend_from_slice(b"not the pinned archive");
    std::fs::write(&kept, swapped).unwrap();
    assert!(store.launch_copy("kit", &entry.sha256).is_ok());
    assert!(
        store.verified_copy("kit", &entry.sha256, false).is_err(),
        "the stamp a tree-only check saw can't stand in for checking the archive"
    );
}

#[test]
fn a_pipe_in_the_archive_place_is_refused_without_waiting_for_a_writer() {
    let dir = tempfile::tempdir().unwrap();
    let fifo = dir.path().join("kit.tar.gz");
    let path = std::ffi::CString::new(fifo.to_str().unwrap()).unwrap();
    assert_eq!(unsafe { libc::mkfifo(path.as_ptr(), 0o600) }, 0);
    assert_eq!(archive_stamp(&fifo), Err(CopyProblem::Gone));
}

#[test]
fn an_archive_that_cant_be_read_stays_unreadable_and_a_missing_one_is_gone() {
    let dir = tempfile::tempdir().unwrap();
    let missing = dir.path().join("missing.tar.gz");
    assert_eq!(archive_stamp(&missing), Err(CopyProblem::Gone));
    let locked = dir.path().join("locked.tar.gz");
    std::fs::write(&locked, b"archive").unwrap();
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o000)).unwrap();
    let readable_anyway = std::fs::File::open(&locked).is_ok();
    if !readable_anyway {
        assert_eq!(archive_stamp(&locked), Err(CopyProblem::Unreadable));
    }
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o600)).unwrap();
    assert!(archive_stamp(&locked).is_ok());
    assert_eq!(archive_present(&locked), Ok(()));
    assert_eq!(archive_present(&missing), Err(CopyProblem::Gone));
    assert_eq!(archive_present(dir.path()), Err(CopyProblem::Gone));
    let shut = dir.path().join("shut");
    std::fs::create_dir(&shut).unwrap();
    std::fs::write(shut.join("kit.tar.gz"), b"archive").unwrap();
    std::fs::set_permissions(&shut, std::fs::Permissions::from_mode(0o000)).unwrap();
    let searchable_anyway = std::fs::symlink_metadata(shut.join("kit.tar.gz")).is_ok();
    if !searchable_anyway {
        assert_eq!(
            archive_present(&shut.join("kit.tar.gz")),
            Err(CopyProblem::Unreadable),
            "an archive Ardia can't look at yet stays eligible for a retry"
        );
    }
    std::fs::set_permissions(&shut, std::fs::Permissions::from_mode(0o700)).unwrap();
}

#[test]
fn a_stricter_store_never_reuses_a_looser_stores_verified_stamp() {
    let dir = tempfile::tempdir().unwrap();
    let archive = good_archive("kit");
    let entry = pin_entry("kit", &archive);
    fetch_from(dir.path(), &entry, &archive).unwrap();
    let loose = Store::new(dir.path().join("OfficialPlugins"));
    assert!(loose.verified_copy("kit", &entry.sha256, true).is_ok());
    assert!(loose.verified_copy("kit", &entry.sha256, false).is_ok());
    let mut strict = Store::new(dir.path().join("OfficialPlugins"));
    strict.limits = Limits {
        download: 16,
        ..Limits::default()
    };
    assert!(
        strict.verified_copy("kit", &entry.sha256, false).is_err(),
        "a pin verified under looser limits never stands for a stricter store"
    );
    assert!(loose.verified_copy("kit", &entry.sha256, true).is_ok());
}

#[test]
fn removing_an_official_copy_counts_only_a_missing_folder_as_gone() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::new(dir.path().join("OfficialPlugins"));
    assert!(store.remove("kit"), "a folder that was never there is gone");
    let folder = store.plugin_folder("kit");
    std::fs::create_dir_all(folder.join("copy")).unwrap();
    std::fs::write(folder.join("copy").join("plugin.json"), "{}").unwrap();
    assert!(store.remove("kit"));
    assert!(std::fs::symlink_metadata(&folder).is_err());

    for kind in [
        std::io::ErrorKind::NotFound,
        std::io::ErrorKind::NotADirectory,
    ] {
        assert!(folder_absent(&std::io::Error::from(kind)), "{kind:?}");
    }
    for kind in [
        std::io::ErrorKind::PermissionDenied,
        std::io::ErrorKind::TimedOut,
        std::io::ErrorKind::Interrupted,
        std::io::ErrorKind::Other,
    ] {
        assert!(
            !folder_absent(&std::io::Error::from(kind)),
            "{kind:?} says nothing about whether the folder is there"
        );
    }
}
