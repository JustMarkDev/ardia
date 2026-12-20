use serde::Serialize;
use serde_json::Value;
use std::{io, time::Duration};

const CLIENT_PROTOCOL: u64 = 4;
const MIN_APP_PROTOCOL: u64 = 4;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) enum Status {
    Disabled,
    NotRunning,
    Ready,
    Busy,
    Refused,
    TimedOut,
    UpdateClient,
    UpdateApp,
    InvalidReply,
    Unavailable,
}

pub(super) fn probe(
    exchange: impl FnOnce(&[u8], Duration, &mut [u8]) -> io::Result<usize>,
) -> Status {
    let hello = format!(
        "{{\"id\":1,\"method\":\"hello\",\"params\":{{\"protocol\":{CLIENT_PROTOCOL}}}}}\n"
    );
    let mut buffer = [0; 4096];
    let count = match exchange(hello.as_bytes(), Duration::from_secs(2), &mut buffer) {
        Ok(count) => count,
        Err(error) => {
            return match error.kind() {
                io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused => Status::NotRunning,
                io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock => Status::TimedOut,
                io::ErrorKind::PermissionDenied => Status::Refused,
                _ => Status::Unavailable,
            };
        }
    };
    let Some(line) = buffer
        .get(..count)
        .and_then(|reply| reply.strip_suffix(b"\n"))
    else {
        return Status::InvalidReply;
    };
    let Ok(reply) = serde_json::from_slice::<Value>(line) else {
        return Status::InvalidReply;
    };
    if let Some(error) = reply.get("error") {
        if reply.get("result").is_some()
            || !(reply["id"] == 1 || reply.get("id").is_some_and(Value::is_null))
        {
            return Status::InvalidReply;
        }
        return match error["code"].as_str() {
            Some("busy") => Status::Busy,
            Some("refused") => Status::Refused,
            Some("unsupported_protocol") => Status::UpdateClient,
            _ => Status::InvalidReply,
        };
    }
    let result = &reply["result"];
    if reply["id"] != 1 || result["app"] != "Ardia" {
        return Status::InvalidReply;
    }
    match (
        result["protocol"].as_u64(),
        result["minClientProtocol"].as_u64(),
    ) {
        (Some(protocol), Some(min)) if min > 0 && min <= protocol => {
            if CLIENT_PROTOCOL < min {
                Status::UpdateClient
            } else if protocol < MIN_APP_PROTOCOL {
                Status::UpdateApp
            } else {
                Status::Ready
            }
        }
        _ => Status::InvalidReply,
    }
}
