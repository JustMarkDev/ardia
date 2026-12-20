use std::io::{self, BufRead, Read};
use std::sync::Weak;
use std::sync::mpsc::{RecvTimeoutError, sync_channel};
use std::time::Duration;

use serde_json::{Value, json};

use super::ControlError;
use crate::coordinator::AppCoordinator;

pub const MAX_LINE: usize = 1024 * 1024;
pub const ANSWER_TIMEOUT: Duration = Duration::from_secs(5);
pub const APPLY_TIMEOUT: Duration = Duration::from_secs(110);

pub(crate) fn read_line(reader: &mut impl BufRead, line: &mut Vec<u8>) -> io::Result<bool> {
    let room = (MAX_LINE + 1).saturating_sub(line.len()) as u64;
    let read = reader.take(room).read_until(b'\n', line)?;
    if read == 0 && line.is_empty() {
        return Ok(false);
    }
    if line.len() > MAX_LINE {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "the request is too long",
        ));
    }
    if !line.ends_with(b"\n") {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "the request did not end with a newline",
        ));
    }
    Ok(true)
}

pub(crate) fn reply(id: Value, answer: Result<Value, ControlError>) -> Value {
    match answer {
        Ok(result) => json!({ "id": id, "result": result }),
        Err(error) => {
            json!({ "id": id, "error": { "code": error.code, "message": error.message } })
        }
    }
}

pub fn answer_line(line: &[u8], coordinator: &Weak<AppCoordinator>) -> Value {
    answer_line_from(0, line, coordinator)
}

pub fn answer_line_from(connection: u64, line: &[u8], coordinator: &Weak<AppCoordinator>) -> Value {
    answer_request(connection, 0, line, coordinator, None).0
}

pub fn answer_wire_line(
    connection: u64,
    request: u64,
    line: &[u8],
    coordinator: &Weak<AppCoordinator>,
) -> String {
    answer_wire_line_with(connection, request, line, coordinator, None)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Peer {
    Here,
    #[cfg(unix)]
    DoneWriting,
    Gone,
}

pub(crate) fn answer_wire_line_with(
    connection: u64,
    request: u64,
    line: &[u8],
    coordinator: &Weak<AppCoordinator>,
    peer: Option<&dyn Fn() -> Peer>,
) -> String {
    let (answer, mutating) = answer_request(connection, request, line, coordinator, peer);
    crate::control_protocol::fitted_reply(&answer, mutating)
}

#[cfg(unix)]
pub(crate) fn answer_wire_parsed_with(
    connection: u64,
    request: u64,
    parsed: Result<crate::control_protocol::Request, (Value, ControlError)>,
    coordinator: &Weak<AppCoordinator>,
    peer: Option<&dyn Fn() -> Peer>,
) -> String {
    let _counting = crate::counted::carried().enter();
    let (answer, mutating) = match parsed {
        Ok(parsed) => {
            let mutating = crate::control_protocol::mutates(&parsed.method);
            (
                answer_parsed(connection, request, parsed, coordinator, peer),
                mutating,
            )
        }
        Err((id, problem)) => (reply(id, Err(problem)), false),
    };
    crate::control_protocol::fitted_reply(&answer, mutating)
}

fn answer_request(
    connection: u64,
    request: u64,
    line: &[u8],
    coordinator: &Weak<AppCoordinator>,
    peer: Option<&dyn Fn() -> Peer>,
) -> (Value, bool) {
    let _counting = crate::counted::carried().enter();
    let parsed = match crate::control_protocol::parse_request(line) {
        Ok(request) => request,
        Err((id, problem)) => return (reply(id, Err(problem)), false),
    };
    let mutating = crate::control_protocol::mutates(&parsed.method);
    (
        answer_parsed(connection, request, parsed, coordinator, peer),
        mutating,
    )
}

fn post_under(
    coordinator: &AppCoordinator,
    ticket: crate::request_ticket::Ticket,
    job: impl FnOnce(&AppCoordinator) + Send + 'static,
) {
    coordinator.post(move |coordinator| {
        crate::request_ticket::under(Some(ticket), || job(coordinator));
    });
}

fn answer_parsed(
    connection: u64,
    request: u64,
    parsed: crate::control_protocol::Request,
    coordinator: &Weak<AppCoordinator>,
    peer: Option<&dyn Fn() -> Peer>,
) -> Value {
    let crate::control_protocol::Request {
        id,
        method,
        params,
        activation,
    } = parsed;
    if method == "profile"
        && (params.is_null() || params.is_object())
        && (connection == 0
            || coordinator
                .upgrade()
                .is_some_and(|c| c.control_admits(connection, &method).is_ok()))
    {
        return reply(id, Ok(ardia_profile::trace::flight::profile()));
    }
    let Some(coordinator) = coordinator.upgrade() else {
        return reply(
            id,
            Err(ControlError::new("failed", "Ardia is shutting down.")),
        );
    };
    let _span = ardia_profile::span(ardia_profile::Span::ControlRequest);
    let socket_family = socket_call_field(&method);
    if method == crate::control_protocol::OPEN_QUEUED {
        let answer = coordinator
            .control_admits(connection, &method)
            .and_then(|()| coordinator.open_queued(&params));
        note_socket_call(socket_family, &answer);
        return reply(id, answer);
    }
    if (method == "methods" || (method == "status" && !crate::synthetic_input::enabled()))
        && (params.is_null() || params.is_object())
    {
        let answer = coordinator.control_admits(connection, &method).map(|()| {
            if method == "methods" {
                crate::control_protocol::catalog()
            } else {
                coordinator.control_status()
            }
        });
        note_socket_call(socket_family, &answer);
        return reply(id, answer);
    }
    let abandoned = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let (sender, receiver) = sync_channel(1);
    let usage = method == "workspace" && params.get("usage") == Some(&Value::Bool(true));
    let answers_later = crate::control_ops::table::find(&method)
        .filter(|entry| matches!(entry.run, crate::control_ops::table::Run::Later(_)));
    let waits = if let Some(wait) = answers_later.and_then(|entry| entry.wait) {
        wait
    } else if socket_family == "cli_socket_calls_workspace" {
        APPLY_TIMEOUT
    } else {
        ANSWER_TIMEOUT
    };
    let ticket =
        crate::request_ticket::Ticket::admitted(coordinator.clock(), waits, abandoned.clone());
    if let Some(entry) = answers_later {
        post_under(&coordinator, ticket, move |coordinator| {
            let done: crate::control_ops::table::Done = Box::new(move |answer| {
                let _ = sender.send(answer);
            });
            let admitted = coordinator
                .control_admits(connection, &method)
                .and_then(|()| entry.checked(&params));
            match (admitted, &entry.run) {
                (Err(problem), _) => done(Err(problem)),
                (Ok(()), crate::control_ops::table::Run::Later(run)) => {
                    run(coordinator, connection, params, done)
                }
                (Ok(()), crate::control_ops::table::Run::Now(run)) => {
                    done(run(coordinator, connection, &params))
                }
            }
        });
    } else if method == crate::control_protocol::OPEN_WINDOW && params.get("more").is_some() {
        post_under(&coordinator, ticket, move |coordinator| {
            crate::launch_open::handoff::receive(
                coordinator,
                connection,
                params,
                Box::new(move |answer| {
                    let _ = sender.send(answer);
                }),
            );
        });
    } else if method == "windows" {
        post_under(&coordinator, ticket, move |coordinator| {
            if let Err(problem) = coordinator.control_admits(connection, &method) {
                let _ = sender.send(Err(problem));
                return;
            }
            coordinator.read_windows(&params, move |answer| {
                let _ = sender.send(answer);
            });
        });
    } else if usage
        || method == "tabs.consoleDelta"
        || method == crate::control_protocol::OPEN_WINDOW
    {
        post_under(&coordinator, ticket, move |coordinator| {
            if let Err(problem) = coordinator.control_admits(connection, &method) {
                let _ = sender.send(Err(problem));
                return;
            }
            let done = move |answer| {
                let _ = sender.send(answer);
            };
            if method == crate::control_protocol::OPEN_WINDOW {
                coordinator.open_launch_window_then(&params, done);
            } else if usage {
                coordinator.read_workspace_usage(params, done);
            } else {
                coordinator.read_console_delta(params, done);
            }
        });
    } else if method == crate::control_methods::DEVTOOLS_ENDPOINT {
        let consent = crate::counted::token();
        post_under(&coordinator, ticket, move |coordinator| {
            let done = move |answer: Result<Value, ControlError>| {
                crate::engine_cli_counts::note_devtools_endpoint(consent.as_ref(), &answer);
                let _ = sender.send(answer);
            };
            let checked = crate::control_methods::params_problem(&method, &params, &[])
                .map_or_else(|| coordinator.control_admits(connection, &method), Err);
            match checked {
                Ok(()) => coordinator.read_devtools_endpoint(connection, done),
                Err(problem) => done(Err(problem)),
            }
        });
    } else {
        let serving = abandoned.clone();
        post_under(&coordinator, ticket, move |coordinator| {
            let answer = crate::control_events::serving(request, serving, || {
                coordinator.answer_control_with_activation(connection, &method, &params, activation)
            });
            let _ = sender.send(answer);
        });
    }
    let gate = coordinator.weak();
    drop(coordinator);
    ardia_profile::strict::blocking(ardia_profile::strict::Blocking::Ipc);
    let deadline = std::time::Instant::now() + waits;
    let poll_slice = Duration::from_millis(100);
    let answer = loop {
        let now = std::time::Instant::now();
        if now >= deadline {
            crate::control_events::abandon_request(connection, request, &abandoned);
            break Err(ControlError::new(
                "failed",
                crate::control_protocol::NO_ANSWER_IN_TIME,
            ));
        }
        let slice = (deadline - now).min(poll_slice);
        match receiver.recv_timeout(slice) {
            Ok(answer) => break answer,
            Err(RecvTimeoutError::Timeout) => {
                if gate
                    .upgrade()
                    .is_some_and(|c| !c.control_connection_live(connection))
                {
                    crate::control_events::abandon_request(connection, request, &abandoned);
                    break Err(ControlError::new("failed", crate::ipc::LEFT_BEFORE_ANSWER));
                }
                if peer.map_or(Peer::Here, |peer| peer()) == Peer::Gone {
                    crate::control_events::abandon_request(connection, request, &abandoned);
                    break Err(ControlError::new("failed", crate::ipc::LEFT_BEFORE_ANSWER));
                }
            }
            Err(RecvTimeoutError::Disconnected) => {
                break Err(ControlError::new(
                    "failed",
                    "Ardia stopped before answering.",
                ));
            }
        }
    };
    note_socket_call(socket_family, &answer);
    reply(id, answer)
}

pub(crate) fn socket_call_field(method: &str) -> &'static str {
    match method.split('.').next().unwrap_or_default() {
        "run" | "apply" | "workspace" | "offscreen" | "spaces" | "tabGroups" => {
            "cli_socket_calls_workspace"
        }
        "tabs" | "closed" => "cli_socket_calls_tabs",
        "windows" | "littleArdia" => "cli_socket_calls_windows",
        "profiles" => "cli_socket_calls_profiles",
        "splits" => "cli_socket_calls_splits",
        "peek" => "cli_socket_calls_peek",
        "bookmarks" => "cli_socket_calls_bookmarks",
        "history" => "cli_socket_calls_history",
        "downloads" => "cli_socket_calls_downloads",
        "settings" | "search" => "cli_socket_calls_settings",
        "sites" => "cli_socket_calls_sites",
        "extensions" => "cli_socket_calls_extensions",
        "plugins" => "cli_socket_calls_plugins",
        "media" => "cli_socket_calls_media",
        "sync" => "cli_socket_calls_sync",
        "passwords" | "autofill" => "cli_socket_calls_secrets",
        "pins" => "cli_socket_calls_pins",
        "favicons" => "cli_socket_calls_favicons",
        "sharedFolders" => "cli_socket_calls_shared_folders",
        "live" => "cli_socket_calls_live",
        "presets" => "cli_socket_calls_presets",
        "airTraffic" => "cli_socket_calls_air_traffic",
        "permissions" => "cli_socket_calls_permissions",
        "menus" => "cli_socket_calls_menus",
        "devtools" => "cli_socket_calls_devtools",
        "files" => "cli_socket_calls_files",
        _ => "cli_socket_calls_core",
    }
}

fn note_socket_call(field: &'static str, answer: &Result<Value, ControlError>) {
    ardia_telemetry::counts::count(field);
    let failed = match answer {
        Ok(result) => result.get("ok").and_then(Value::as_bool) == Some(false),
        Err(_) => true,
    };
    if failed {
        ardia_telemetry::counts::count("cli_socket_call_failures");
    }
}

pub(crate) static REQUESTS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

pub(crate) fn connection_ended(connection: u64, coordinator: &Weak<AppCoordinator>, owner: String) {
    crate::launch_open::handoff::forget(connection);
    crate::control_tabs::release_holds_of(connection);
    crate::control_ops::table::connection_closed(connection);
    if let Some(coordinator) = coordinator.upgrade() {
        coordinator.control_closed(connection);
        coordinator.post(move |coordinator| {
            crate::control_ops::devtools::close_for(coordinator, connection, &owner);
            crate::control_ops::windows::close_private_windows_of(coordinator, connection);
            crate::control_ops::tab_fork::close_clones_of(coordinator, connection);
            coordinator.with_program_control(|book| book.closed(connection));
            coordinator.end_handoffs_for(connection);
            coordinator.forget_agent_inputs(connection);
            coordinator.push_cli_holds();
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_complete_json_fragment_without_a_newline_is_rejected() {
        let mut reader = &b"{\"id\":1}"[..];
        let mut line = Vec::new();
        assert_eq!(
            read_line(&mut reader, &mut line).unwrap_err().kind(),
            io::ErrorKind::InvalidData
        );
    }
}
