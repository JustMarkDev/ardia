use crate::control_protocol::OPEN_WINDOW;
use crate::ipc::wire::MAX_LINE;
use serde_json::{Value, json};
use std::io;
use std::time::Duration;

use super::{LaunchConfig, Reply, RunningArdia};
use crate::launch_open::{LAUNCH_URLS, LaunchWindow};

pub(crate) fn window(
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
