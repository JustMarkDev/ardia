use crate::control_protocol::OPEN_WINDOW;
use crate::ipc::wire::MAX_LINE;
use serde_json::{Value, json};
use std::io;
use std::time::Duration;

use super::{LaunchConfig, Reply, RunningArdia};
use crate::launch_open::{LAUNCH_URLS, LaunchWindow};

pub(in crate::instance) fn window(
    config: &LaunchConfig,
    window: LaunchWindow,
    wait: Duration,
    queue: Option<&std::path::Path>,
    who: &str,
) -> Result<i32, String> {
    let private = window == LaunchWindow::Private;
    let mut app = match RunningArdia::connect(&config.socket_path(), wait) {
        Ok(app) => app,
        Err(problem) => {
            if !private && let Some(code) = super::leave_for_later(config, queue, who) {
                return Ok(code);
            }
            return Err(format!(
                "Couldn't ask the running Ardia to open a window: {problem}"
            ));
        }
    };
    send(&mut app, private, &config.open_urls)?;
    Ok(0)
}

fn batch(id: usize, private: bool, urls: &[String], continuation: Option<&str>) -> (usize, Value) {
    let mut params = json!({"private":private,"urls":[],"more":false});
    if let Some(key) = continuation {
        params["continuation"] = json!(key);
    }
    let frame = json!({"id":id,"method":OPEN_WINDOW,"params":params});
    let mut bytes = frame.to_string().len() + 1;
    let mut count = 0;
    for url in urls.iter().take(LAUNCH_URLS) {
        bytes += json!(url).to_string().len() + usize::from(count > 0);
        if bytes > MAX_LINE {
            break;
        }
        count += 1;
    }
    params["urls"] = json!(&urls[..count]);
    params["more"] = json!(count < urls.len());
    (count, params)
}

fn send(app: &mut RunningArdia, private: bool, urls: &[String]) -> Result<(), String> {
    let mut offset = 0;
    let mut accepted = 0;
    let mut continuation: Option<String> = None;
    let mut skipped = Vec::new();
    loop {
        let (count, params) = batch(offset, private, &urls[offset..], continuation.as_deref());
        if count == 0 && offset < urls.len() {
            skipped.push(offset + 1);
            offset += 1;
            if offset == urls.len() {
                break;
            }
            continue;
        }
        let progress = || {
            format!(
                "Ardia confirmed {accepted} of {} links before this request",
                urls.len()
            )
        };
        let reply = match app.ask(offset, OPEN_WINDOW, params) {
            Ok(Reply::Answered(value)) => value,
            Ok(Reply::Refused { code, message })
                if code == "unknown_method"
                    || (code == "bad_request"
                        && message.starts_with("open_window: This method takes no more ")) =>
            {
                return Err(format!(
                    "{}. The running version of Ardia does not support launch handoff. Restart Ardia with the updated build.",
                    progress()
                ));
            }
            Ok(Reply::Refused { message, .. }) => {
                return Err(format!(
                    "{}. Request refused: {message}. Outcome unknown.",
                    progress()
                ));
            }
            Ok(Reply::Later) => {
                return Err(format!(
                    "{}. The request timed out. Outcome unknown.",
                    progress()
                ));
            }
            Err(error) => return Err(format!("{}. Outcome unknown: {error}", progress())),
        };
        let indices = reply["accepted"]
            .as_array()
            .ok_or_else(|| format!("{}. Invalid response. Outcome unknown.", progress()))?;
        let mut next = indices.iter().peekable();
        for index in 0..count {
            if next.next_if(|item| **item == index).is_none() {
                skipped.push(offset + index + 1);
            }
        }
        if next.next().is_some() {
            return Err(format!(
                "{}. Invalid link positions. Outcome unknown.",
                progress()
            ));
        }
        accepted += indices.len();
        offset += count;
        if offset == urls.len() {
            break;
        }
        let key = reply["continuation"]
            .as_str()
            .filter(|s| !s.is_empty() && s.len() <= 64)
            .ok_or_else(|| {
                format!(
                    "Ardia confirmed {accepted} of {} links but provided no valid continuation.",
                    urls.len()
                )
            })?;
        continuation = Some(key.to_owned());
    }
    if !skipped.is_empty() {
        return Err(format!(
            "Ardia accepted {accepted} of {} links. Skipped positions: {skipped:?}",
            urls.len()
        ));
    }
    Ok(())
}

pub(super) fn confirmed(running: &mut RunningArdia, urls: &[String]) -> io::Result<usize> {
    let mut confirmed = 0;
    for (index, url) in urls.iter().enumerate() {
        match running.ask(index + 1, "open_url", serde_json::json!({ "url": url }))? {
            Reply::Answered(_) => confirmed += 1,
            Reply::Later | Reply::Refused { .. } => break,
        }
    }
    Ok(confirmed)
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use crate::cli::{CliOutcome, LaunchConfig};
    use crate::instance::hand_off_with;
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
            let error = super::window(
                &config,
                super::LaunchWindow::New,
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
        let error = super::window(
            &config,
            super::LaunchWindow::Private,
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
}

#[test]
fn escaped_urls_fit_the_wire_limit_including_the_newline() {
    let url = format!("https://a.test/{}", "\"".repeat(MAX_LINE / 4));
    let urls = vec![url.clone(), url];
    let (count, params) = batch(64, true, &urls, Some("next"));
    let line = json!({"id":64,"method":OPEN_WINDOW,"params":params}).to_string();
    assert_eq!(count, 1);
    assert!(line.len() < MAX_LINE);
    assert_eq!(params["more"], true);
}
