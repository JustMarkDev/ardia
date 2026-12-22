use std::sync::Arc;
use std::time::Duration;

use ardia_shell::Responder;
use base64::Engine as _;
use serde_json::{Map, Value, json};

use super::super::process::decode;
use super::{
    DEFAULT_TIMEOUT, Handle, MAX_BODY_BYTES, MAX_TIMEOUT, MODULE, Open, PluginCtx, STOPPED,
    client_builder, header_list,
};

pub(super) struct FetchInit {
    method: String,
    headers: Vec<(String, String)>,
    body: Option<Vec<u8>>,
    timeout: Duration,
    stream: bool,
    base64: bool,
}

pub(super) fn fetch_init(options: &Map<String, Value>) -> Result<FetchInit, String> {
    let method = options
        .get("method")
        .and_then(Value::as_str)
        .unwrap_or("GET")
        .to_ascii_uppercase();
    if method.is_empty() || method.len() > 16 || !method.chars().all(|c| c.is_ascii_alphabetic()) {
        return Err("method must be an HTTP method like GET or POST".into());
    }
    let headers = header_list(options.get("headers"))?;
    let body = match (options.get("body"), options.get("bodyBase64")) {
        (Some(Value::String(text)), _) => Some(text.as_bytes().to_vec()),
        (_, Some(Value::String(encoded))) => Some(
            base64::engine::general_purpose::STANDARD
                .decode(encoded)
                .map_err(|_| "bodyBase64 isn't base64")?,
        ),
        (None | Some(Value::Null), None | Some(Value::Null)) => None,
        _ => return Err("body must be a string".into()),
    };
    let timeout = match options.get("timeoutMs").and_then(Value::as_u64) {
        Some(ms) => Duration::from_millis(ms).min(MAX_TIMEOUT),
        None => DEFAULT_TIMEOUT,
    };
    let base64 = match options.get("encoding") {
        Some(Value::String(encoding)) if encoding == "base64" => true,
        Some(Value::String(encoding)) if encoding == "utf8" => false,
        None => false,
        _ => return Err("encoding must be utf8 or base64".into()),
    };
    Ok(FetchInit {
        base64,
        method,
        headers,
        body,
        timeout,
        stream: options
            .get("stream")
            .and_then(Value::as_bool)
            .unwrap_or(false),
    })
}

fn header_map(headers: &reqwest::header::HeaderMap) -> Value {
    let mut out = Map::new();
    for (name, value) in headers {
        let Ok(value) = value.to_str() else {
            continue;
        };
        match out.get_mut(name.as_str()) {
            Some(Value::String(joined)) => {
                joined.push_str(", ");
                joined.push_str(value);
            }
            _ => {
                out.insert(name.as_str().to_owned(), Value::String(value.to_owned()));
            }
        }
    }
    Value::Object(out)
}

pub(super) fn describe(error: &reqwest::Error) -> String {
    if error.is_timeout() {
        "the request timed out".into()
    } else if error.is_connect() {
        "the server couldn't be reached".into()
    } else if let Some(refused) = crate::net::redirects::refused(error) {
        refused.to_string()
    } else {
        format!("the request failed ({error})")
    }
}

pub(super) fn run_fetch(
    ctx: &Arc<PluginCtx>,
    open: &Arc<Open>,
    url: url::Url,
    init: FetchInit,
    responder: Responder,
) {
    let id = open.reserve();
    let (abort_tx, mut abort_rx) = futures::channel::oneshot::channel::<()>();
    if let Err(problem) = open.insert(id, Handle::Fetch(abort_tx)) {
        return responder.reject(problem);
    }
    let kept = Arc::clone(open);
    ctx.audit.record("net", &format!("{} {url}", init.method));
    let started = ctx.spawn_thread("fetch", move |ctx| {
        let mut responder = Some(responder);
        let outcome = (|| -> Result<(), String> {
            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .map_err(|error| format!("the request couldn't be made ({error})"))?;
            let client = client_builder(init.timeout)
                .build()
                .map_err(|error| format!("the request couldn't be made ({error})"))?;
            let method = reqwest::Method::from_bytes(init.method.as_bytes())
                .map_err(|_| "the method isn't valid".to_owned())?;
            let mut request = client.request(method, url);
            for (name, value) in &init.headers {
                request = request.header(name.as_str(), value.as_str());
            }
            if let Some(body) = init.body {
                request = request.body(body);
            }
            runtime.block_on(async {
                let sent = futures::future::select(Box::pin(request.send()), &mut abort_rx).await;
                let mut response = match sent {
                    futures::future::Either::Left((Ok(response), _)) => response,
                    futures::future::Either::Left((Err(error), _)) => return Err(describe(&error)),
                    futures::future::Either::Right(_) => {
                        return Err("the request was aborted".into());
                    }
                };
                let status = response.status().as_u16();
                let headers = header_map(response.headers());
                if init.stream
                    && let Some(responder) = responder.take()
                {
                    responder.resolve(json!({ "id": id, "status": status, "headers": headers }));
                }
                let mut carry = Vec::new();
                let mut body = Vec::new();
                loop {
                    let next =
                        futures::future::select(Box::pin(response.chunk()), &mut abort_rx).await;
                    let chunk = match next {
                        futures::future::Either::Left((Ok(Some(chunk)), _)) => chunk,
                        futures::future::Either::Left((Ok(None), _)) => break,
                        futures::future::Either::Left((Err(error), _)) => {
                            return Err(describe(&error));
                        }
                        futures::future::Either::Right(_) => {
                            return Err("the request was aborted".into());
                        }
                    };
                    if init.stream {
                        let data = if init.base64 {
                            base64::engine::general_purpose::STANDARD.encode(&chunk)
                        } else {
                            decode(&mut carry, &chunk)
                        };
                        if !data.is_empty()
                            && !ctx.emit_waiting(
                                MODULE,
                                "chunk",
                                &json!({ "id": id, "data": data }),
                                &|| kept.holds(id),
                            )
                        {
                            return Err(STOPPED.into());
                        }
                    } else {
                        body.extend_from_slice(&chunk);
                        if body.len() > MAX_BODY_BYTES {
                            return Err(format!(
                                "the answer is over {} MB",
                                MAX_BODY_BYTES / 1024 / 1024
                            ));
                        }
                    }
                }
                if let Some(responder) = responder.take() {
                    let body = if init.base64 {
                        base64::engine::general_purpose::STANDARD.encode(body)
                    } else {
                        String::from_utf8_lossy(&body).into_owned()
                    };
                    responder.resolve(json!({
                        "status": status,
                        "headers": headers,
                        "body": body,
                    }));
                }
                Ok(())
            })
        })();
        kept.remove(id);
        match (responder, outcome) {
            (Some(responder), Err(problem)) => responder.reject(problem),
            (Some(responder), Ok(())) => responder.reject("the request ended without an answer"),
            (None, outcome) if init.stream => {
                ctx.emit_waiting(
                    MODULE,
                    "end",
                    &json!({ "id": id, "error": outcome.err() }),
                    &|| true,
                );
            }
            (None, _) => {}
        }
    });
    if !started {
        open.remove(id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use super::super::checked_url;

    #[test]
    fn fetch_options_are_checked() {
        let mut options = Map::new();
        options.insert("method".into(), json!("post"));
        options.insert("headers".into(), json!({ "x-a": "1" }));
        options.insert("body".into(), json!("hi"));
        options.insert("stream".into(), json!(true));
        let init = fetch_init(&options).unwrap();
        assert_eq!(init.method, "POST");
        assert!(init.stream);
        assert_eq!(init.body.as_deref(), Some(&b"hi"[..]));
        options.insert("headers".into(), json!({ "x-a": "1\r\nInjected: yes" }));
        assert!(fetch_init(&options).is_err());
        assert!(checked_url("file:///etc/passwd", &["http", "https"]).is_err());
        assert!(checked_url("wss://example.com/socket", &["ws", "wss"]).is_ok());
    }
}
