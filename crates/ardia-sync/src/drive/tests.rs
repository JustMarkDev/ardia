use std::cell::Cell;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::sync::Arc;
use std::time::{Duration, Instant};

use ardia_state::sync_engine::Transport;
use ardia_state::sync_engine::sync_core::SyncKeys;

use super::super::vault::{ChainStatus, Vault};
use super::*;

thread_local! { static PORT: Cell<Option<u16>> = const { Cell::new(None) }; }

pub(super) fn active() -> bool {
    PORT.get().is_some()
}

pub(super) fn redirect(url: Url) -> Url {
    let Some(port) = PORT.get() else { return url };
    let mut local = Url::parse(&format!("http://127.0.0.1:{port}")).unwrap();
    local.set_path(url.path());
    local.set_query(url.query());
    local
}

struct Deadline<'a> {
    stream: &'a TcpStream,
    at: Instant,
}

impl Read for Deadline<'_> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let remaining = self.at.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Err(io::ErrorKind::TimedOut.into());
        }
        self.stream.set_read_timeout(Some(remaining))?;
        let mut stream = self.stream;
        stream.read(buffer)
    }
}

fn server(replies: Vec<(u16, String)>, run: impl FnOnce()) -> Vec<(String, Vec<u8>)> {
    server_bytes(
        replies
            .into_iter()
            .map(|(status, body)| (status, body.into_bytes()))
            .collect(),
        run,
    )
}

fn server_bytes(replies: Vec<(u16, Vec<u8>)>, run: impl FnOnce()) -> Vec<(String, Vec<u8>)> {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    listener.set_nonblocking(true).unwrap();
    PORT.set(Some(listener.local_addr().unwrap().port()));
    let responder = std::thread::spawn(move || {
        let deadline = Instant::now() + Duration::from_secs(10);
        let mut requests = Vec::new();
        for (status, body) in replies {
            let mut stream = loop {
                match accept_blocking_stream(&listener) {
                    Ok(stream) => break stream,
                    Err(error)
                        if error.kind() == io::ErrorKind::WouldBlock
                            && Instant::now() < deadline =>
                    {
                        std::thread::sleep(Duration::from_millis(5));
                    }
                    Err(error) => panic!("missing fake Drive request: {error}"),
                }
            };
            stream.set_nonblocking(false).unwrap();
            stream
                .set_write_timeout(Some(Duration::from_secs(2)))
                .unwrap();
            let mut reader = BufReader::new(Deadline {
                stream: &stream,
                at: Instant::now() + Duration::from_secs(5),
            });
            let mut headers = String::new();
            loop {
                let from = headers.len();
                assert!(reader.read_line(&mut headers).unwrap() > 0);
                if &headers[from..] == "\r\n" {
                    break;
                }
            }
            let length = headers
                .lines()
                .find_map(|line| {
                    let (name, value) = line.split_once(':')?;
                    name.eq_ignore_ascii_case("content-length")
                        .then(|| value.trim().parse().unwrap())
                })
                .unwrap_or(0);
            let mut request_body = vec![0; length];
            reader.read_exact(&mut request_body).unwrap();
            requests.push((headers, request_body));
            write!(
                stream,
                "HTTP/1.1 {status} Test\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            )
            .unwrap();
            stream.write_all(&body).unwrap();
        }
        requests
    });
    run();
    PORT.set(None);
    responder.join().unwrap()
}

#[cfg(windows)]
#[test]
fn accepted_drive_stream_waits_for_its_read_timeout() {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    listener.set_nonblocking(true).unwrap();
    let _client = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
    let mut stream = accept_blocking_stream(&listener).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_millis(20)))
        .unwrap();
    let error = stream.read(&mut [0]).unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::TimedOut);
}

#[test]
fn renewal_verifies_the_account_before_caching_the_token() {
    let directory = tempfile::tempdir().unwrap();
    let own = Credentials::for_directory(directory.path(), "expected");
    let other = Credentials::for_directory(directory.path(), "other");
    let token = r#"{"access_token":"renewed","token_type":"Bearer","expires_in":3600}"#;
    let account = r#"{"user":{"permissionId":"expected"}}"#;
    let requests = server(
        vec![
            (200, token.into()),
            (200, account.into()),
            (200, token.into()),
            (200, account.into()),
        ],
        || {
            let at = Instant::now() + Duration::from_secs(5);
            assert_eq!(own.token(at).unwrap().as_str(), "renewed");
            assert_eq!(own.token(at).unwrap().as_str(), "renewed");
            assert!(matches!(other.token(at), Err(Problem::Access)));
            assert!(matches!(other.token(at), Err(Problem::Access)));
        },
    );
    for pair in requests.as_chunks::<2>().0 {
        assert!(pair[0].0.starts_with("POST /token "));
        assert!(
            std::str::from_utf8(&pair[0].1)
                .unwrap()
                .contains("grant_type=refresh_token&refresh_token=refresh-test")
        );
        assert!(pair[1].0.starts_with("GET /drive/v3/about?"));
        assert!(
            pair[1]
                .0
                .to_ascii_lowercase()
                .contains("authorization: bearer renewed\r\n")
        );
    }
}

#[test]
fn ambiguous_upload_reuses_the_sealed_body_and_confirms_the_exact_file() {
    let directory = tempfile::tempdir().unwrap();
    let name = "ardia-sync-v1.root.aaaaaaaaaaaaaaaaaaaaaaaaaa.chain";
    let row = json!({"id":"upload", "name": name, "size":"3", "mimeType":BINARY, "md5Checksum":"900150983cd24fb0d6963f7d28e17f72"});
    let requests = server(
        vec![
            (
                200,
                r#"{"access_token":"renewed","token_type":"Bearer","expires_in":3600}"#.into(),
            ),
            (200, r#"{"user":{"permissionId":"account"}}"#.into()),
            (200, r#"{"ids":["upload"]}"#.into()),
            (503, String::new()),
            (409, String::new()),
            (200, row.to_string()),
        ],
        || {
            Drive::new(Credentials::for_directory(directory.path(), "account"))
                .create(name, b"abc")
                .unwrap()
        },
    );
    assert!(
        requests[2]
            .0
            .starts_with("GET /drive/v3/files/generateIds?")
    );
    assert!(requests[3].0.starts_with("POST /upload/drive/v3/files?"));
    assert_eq!(requests[3].0.lines().next(), requests[4].0.lines().next());
    assert_eq!(requests[3].1, requests[4].1);
    let body = std::str::from_utf8(&requests[3].1).unwrap();
    assert!(body.contains(r#""id":"upload""#));
    assert!(body.contains("\r\n\r\nabc\r\n"));
    assert!(requests[5].0.starts_with("GET /drive/v3/files/upload?"));
}

#[test]
fn deferred_scopes_get_the_next_budget_in_order() {
    let directory = tempfile::tempdir().unwrap();
    let credentials = Credentials::for_directory(directory.path(), "account");
    let first = Drive::new(credentials.clone());
    first.begin_read();
    for _ in 0..24 {
        assert!(first.admit_read("app", "file", 1));
    }
    assert!(!first.admit_read("profile-one", "file", 1));
    assert!(!first.admit_read("profile-two", "file", 1));

    let second = Drive::new(credentials.clone());
    second.begin_read();
    assert!(!second.admit_read("app", "file", 1));
    for _ in 0..24 {
        assert!(second.admit_read("profile-one", "file", 1));
    }
    second.finish_read("profile-one");
    assert!(!second.admit_read("profile-two", "file", 1));

    let third = Drive::new(credentials);
    third.begin_read();
    assert!(!third.admit_read("app", "file", 1));
    assert!(third.admit_read("profile-two", "file", 1));
}

fn row(id: &str, name: &str, size: usize) -> serde_json::Value {
    json!({
        "id": id,
        "name": name,
        "size": size.to_string(),
        "mimeType": BINARY,
        "modifiedTime": "2026-01-01T00:00:00Z",
    })
}

fn page(rows: &[serde_json::Value]) -> Vec<u8> {
    serde_json::to_vec(&json!({ "files": rows })).unwrap()
}

fn authorized() -> Vec<(u16, Vec<u8>)> {
    vec![
        (
            200,
            br#"{"access_token":"renewed","token_type":"Bearer","expires_in":3600}"#.to_vec(),
        ),
        (200, br#"{"user":{"permissionId":"account"}}"#.to_vec()),
    ]
}

#[test]
fn damaged_media_backs_off_through_the_vault_and_the_waiting_profile_downloads() {
    let directory = tempfile::tempdir().unwrap();
    let credentials = Credentials::for_directory(directory.path(), "account");
    let keys = Arc::new(SyncKeys::new(&[7; 32]));
    let chain = keys.chain_tag();
    let app = keys.scope_tag("app");
    let profile = keys.scope_tag("p:work");
    let marker = page(&[row("marker", &format!("{ROOT}{chain}.chain"), 0)]);
    let mut damaged: Vec<_> = (0..24)
        .map(|index| {
            let id = ardia_state::sync_engine::sync_core::new_file_id().unwrap();
            row(
                &format!("bad-{index}"),
                &format!("{PREFIX}{chain}.{app}.{id}.nns"),
                3,
            )
        })
        .collect();
    damaged.sort_by(|a, b| a["name"].as_str().cmp(&b["name"].as_str()));
    let good_id = ardia_state::sync_engine::sync_core::new_file_id().unwrap();
    let sealed = keys.seal(b"{}", &profile, &good_id).unwrap();
    let profile_list = page(&[row(
        "good",
        &format!("{PREFIX}{chain}.{profile}.{good_id}.nns"),
        sealed.len(),
    )]);
    let app_list = page(&damaged);
    let mut replies = authorized();
    replies.extend([(200, marker.clone()), (200, app_list.clone())]);
    for entry in damaged {
        replies.extend([(200, b"bad".to_vec()), (200, page(&[entry]))]);
    }
    replies.extend([
        (200, profile_list.clone()),
        (200, marker),
        (200, app_list),
        (200, profile_list),
        (200, sealed),
    ]);
    let requests = server_bytes(replies, || {
        let first = Vault::google_drive(keys.clone(), credentials.clone());
        let app = first.read("app", &[]).unwrap();
        assert_eq!(app.damaged.len(), 24);
        assert!(app.files.is_empty());
        assert_eq!(
            first.read("p:work", &[]).unwrap().pending,
            vec![good_id.clone()]
        );

        let next = Vault::google_drive(keys, credentials);
        assert_eq!(next.read("app", &[]).unwrap().damaged.len(), 24);
        assert_eq!(
            next.read("p:work", &[]).unwrap().files,
            vec![(good_id, "{}".into())]
        );
    });
    assert_eq!(
        requests
            .iter()
            .filter(|(headers, _)| headers.starts_with("GET /drive/v3/files/bad-"))
            .count(),
        24
    );
    assert!(
        requests
            .last()
            .unwrap()
            .0
            .starts_with("GET /drive/v3/files/good?alt=media")
    );
}

#[test]
fn a_missing_drive_marker_is_unavailable_and_a_visible_marker_restores_reads() {
    let directory = tempfile::tempdir().unwrap();
    let credentials = Credentials::for_directory(directory.path(), "account");
    let keys = Arc::new(SyncKeys::new(&[7; 32]));
    let marker = page(&[row(
        "marker",
        &format!("{ROOT}{}.chain", keys.chain_tag()),
        0,
    )]);
    let empty = page(&[]);
    let mut replies = authorized();
    replies.extend([
        (200, empty.clone()),
        (200, empty.clone()),
        (200, marker),
        (200, empty),
    ]);
    server_bytes(replies, || {
        let first = Vault::google_drive(keys.clone(), credentials.clone());
        assert_eq!(first.status(), ChainStatus::Unavailable);
        assert_eq!(
            Vault::google_drive(keys.clone(), credentials.clone()).status(),
            ChainStatus::Unavailable
        );
        let restored = Vault::google_drive(keys, credentials);
        assert_eq!(restored.status(), ChainStatus::Ok);
        assert!(restored.read("app", &[]).unwrap().present.is_empty());
    });
}

#[test]
fn injected_refresh_token_store_drives_renewal_rotation_and_forget_cross_platform() {
    use super::oauth::{RefreshTokenStore, service_for_directory, tests::MemoryRefreshTokenStore};

    let directory = tempfile::tempdir().unwrap();
    let store = Arc::new(MemoryRefreshTokenStore::default());
    let service = service_for_directory(directory.path());
    assert!(store.save(&service, "expected", b"refresh-initial"));

    let session = Credentials::with_store(directory.path(), "expected", store.clone());
    let rotated = r#"{"access_token":"access-rotated","refresh_token":"refresh-rotated","token_type":"Bearer","expires_in":3600}"#;
    let account = r#"{"user":{"permissionId":"expected"}}"#;
    let requests = server(vec![(200, rotated.into()), (200, account.into())], || {
        let at = Instant::now() + Duration::from_secs(5);
        assert_eq!(session.token(at).unwrap().as_str(), "access-rotated");
        assert_eq!(
            store.snapshot(&service, "expected").as_deref(),
            Some(b"refresh-rotated".as_slice())
        );
    });
    assert!(
        std::str::from_utf8(&requests[0].1)
            .unwrap()
            .contains("refresh_token=refresh-initial")
    );

    let failed_rotate = Credentials::with_store(directory.path(), "expected", store.clone());
    store.set_fail_save(true);
    let next_rotated = r#"{"access_token":"access-2","refresh_token":"refresh-2","token_type":"Bearer","expires_in":3600}"#;
    server(
        vec![(200, next_rotated.into()), (200, account.into())],
        || {
            let at = Instant::now() + Duration::from_secs(5);
            assert!(matches!(failed_rotate.token(at), Err(Problem::Access)));
            assert!(failed_rotate.needs_access());
        },
    );
    store.set_fail_save(false);

    assert!(session.forget());
    assert_eq!(store.snapshot(&service, "expected"), None);
    let missing = Credentials::with_store(directory.path(), "expected", store);
    assert!(matches!(
        missing.token(Instant::now() + Duration::from_secs(5)),
        Err(Problem::Access)
    ));
}
