use crate::cli::{CliOutcome, LaunchConfig};
use crate::instance::hand_off_with;
use crate::instance::unix::{QueueDir, without_system_alias};
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixListener;
use std::path::Path;
use std::time::Duration;

fn launch(dir: &Path, switch: &str) -> Box<LaunchConfig> {
    let CliOutcome::Run(config) = crate::cli::parse(
        [
            "ardia".into(),
            "--data-dir".into(),
            dir.as_os_str().to_owned(),
            switch.into(),
            "https://a.test/".into(),
            "https://b.test/".into(),
        ],
        &|_| None,
    ) else {
        panic!("launch arguments")
    };
    config
}

fn serve(
    config: &LaunchConfig,
    mut replies: impl Iterator<Item = Option<Value>> + Send + 'static,
) -> std::thread::JoinHandle<Vec<Value>> {
    let listener = UnixListener::bind(config.socket_path()).unwrap();
    std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(3)))
            .unwrap();
        let mut requests = Vec::new();
        for line in BufReader::new(stream.try_clone().unwrap()).lines() {
            let request: Value = serde_json::from_str(&line.unwrap()).unwrap();
            let Some(mut answer) = replies.next().unwrap() else {
                requests.push(request);
                break;
            };
            if answer.is_null() {
                let links = request["params"]["urls"].as_array().unwrap().len();
                let accepted: Vec<_> = (0..links).collect();
                answer = json!({"result":{"accepted":accepted,"continuation":"next"}});
            }
            answer["id"] = request["id"].clone();
            writeln!(stream, "{answer}").unwrap();
            requests.push(request);
        }
        requests
    })
}

fn hand_off(config: &mut LaunchConfig, reply: Value) -> (i32, Vec<Value>) {
    let server = serve(config, std::iter::repeat(Some(reply)));
    let queue = config.data_dir.join("queue");
    let code = hand_off_with(config, None, Duration::ZERO, Some(&queue));
    assert!(!queue.exists());
    (code, server.join().unwrap())
}

#[test]
fn mac_launch_preserves_link_order_and_window_type_across_the_socket_limit() {
    for (switch, private) in [("--incognito", true), ("--new-window", false)] {
        for count in [0, 2, 64, 65] {
            let dir = tempfile::tempdir().unwrap();
            let mut config = launch(dir.path(), switch);
            config.open_urls = (0..count).map(|i| format!("https://a.test/{i}")).collect();
            let (code, requests) = hand_off(&mut config, Value::Null);
            assert_eq!(code, 0);
            assert_eq!(requests.len(), if count > 64 { 2 } else { 1 });
            for (i, request) in requests.iter().enumerate() {
                let urls = &config.open_urls[i * 64..count.min((i + 1) * 64)];
                assert_eq!(request["method"], "open_window");
                let mut expected = json!({"private":private,"urls":urls,"more":(i+1)*64<count});
                if i > 0 {
                    expected["continuation"] = json!("next");
                }
                assert_eq!(request["params"], expected);
            }
        }
    }
}

#[test]
fn a_partial_batch_does_not_discard_the_remaining_links() {
    let dir = tempfile::tempdir().unwrap();
    let mut config = launch(dir.path(), "--new-window");
    config.open_urls = (0..65).map(|i| format!("https://a.test/{i}")).collect();
    let (code, requests) = hand_off(
        &mut config,
        json!({"result":{"accepted":[0],"continuation":"next"}}),
    );
    assert_eq!(code, 1);
    assert_eq!(requests.len(), 2);
    assert_eq!(requests[1]["params"]["urls"], json!(["https://a.test/64"]));
}

#[test]
fn forwarded_window_reports_progress_after_a_failed_second_batch() {
    for reply in [
        Some(json!({"error":{"code":"refused","message":"refused"}})),
        Some(json!({"error":{"message":crate::control_protocol::NO_ANSWER_IN_TIME}})),
        Some(json!({"result":{"opened":true}})),
        None,
    ] {
        let dir = tempfile::tempdir().unwrap();
        let mut config = launch(dir.path(), "--new-window");
        config.open_urls = (0..65).map(|i| format!("https://a.test/{i}")).collect();
        let server = serve(&config, [Some(Value::Null), reply].into_iter());
        let error = crate::instance::forward_window(
            &config,
            crate::launch_open::LaunchWindow::New,
            Duration::ZERO,
            None,
            "Ardia",
        )
        .unwrap_err();
        assert_eq!(server.join().unwrap().len(), 2);
        assert!(
            error.contains("64 of 65") && error.contains("unknown"),
            "{error}"
        );
    }
}

#[test]
fn launch_handoff_older_instance_explains_how_to_restart_without_retrying() {
    let dir = tempfile::tempdir().unwrap();
    let config = launch(dir.path(), "--incognito");
    let message = crate::control_methods::params_problem(
        "open_window",
        &json!({"more":false}),
        &["private", "urls"],
    )
    .unwrap()
    .message;
    let server = serve(
        &config,
        std::iter::once(Some(
            json!({"error":{"code":"bad_request","message":message}}),
        )),
    );
    let error = crate::instance::forward_window(
        &config,
        crate::launch_open::LaunchWindow::Private,
        Duration::ZERO,
        None,
        "Ardia",
    )
    .unwrap_err();
    assert_eq!(server.join().unwrap().len(), 1);
    assert!(
        error.contains("Restart") && error.contains("updated") && !error.contains("unknown"),
        "{error}"
    );
}

#[test]
fn mac_launch_does_not_retry_an_unconfirmed_window() {
    for switch in ["--incognito", "--new-window"] {
        for reply in [
            json!({"result":{"accepted":[1]}}),
            json!({"result":{"accepted":[1,1]}}),
            json!({"result":{"opened":true}}),
            json!({"result":{"opened":false,"links":2}}),
            json!({"error":{"code":"bad_request","message":"refused"}}),
            json!({"error":{"message":crate::control_protocol::NO_ANSWER_IN_TIME}}),
        ] {
            let dir = tempfile::tempdir().unwrap();
            let mut config = launch(dir.path(), switch);
            let (code, requests) = hand_off(&mut config, reply);
            assert_eq!(code, 1);
            assert_eq!(requests.len(), 1);
        }
    }
}

#[test]
fn mac_launch_queues_only_regular_links_when_the_socket_is_unavailable() {
    let dir = tempfile::tempdir().unwrap();
    let queue = dir.path().join("queue");
    let mut private = launch(dir.path(), "--incognito");
    assert_eq!(
        hand_off_with(&mut private, None, Duration::ZERO, Some(&queue)),
        1
    );
    assert!(!queue.exists());
    let mut regular = launch(dir.path(), "--new-window");
    assert_eq!(
        hand_off_with(&mut regular, None, Duration::ZERO, Some(&queue)),
        0
    );
    assert_eq!(crate::instance::take_queued(&queue), regular.open_urls);
}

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
