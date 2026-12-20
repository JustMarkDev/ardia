use super::{control::Status, *};
use serde_json::json;

const READY: &str = r#"{"id":1,"result":{"app":"Ardia","protocol":4,"minClientProtocol":4}}"#;

fn exchange(line: &str, buffer: &mut [u8]) -> io::Result<usize> {
    let bytes = format!("{line}\n");
    buffer[..bytes.len()].copy_from_slice(bytes.as_bytes());
    Ok(bytes.len())
}

#[test]
fn socket_protocol_and_framing() {
    let cases = [
        (READY, Status::Ready),
        (r#"{"id":null,"error":{"code":"refused"}}"#, Status::Refused),
        (r#"{"id":null,"error":{"code":"busy"}}"#, Status::Busy),
        (
            r#"{"id":1,"error":{"code":"unsupported_protocol"}}"#,
            Status::UpdateClient,
        ),
        (
            r#"{"id":1,"result":{"app":"Ardia","protocol":5,"minClientProtocol":5}}"#,
            Status::UpdateClient,
        ),
        (
            r#"{"id":1,"result":{"app":"Ardia","protocol":3,"minClientProtocol":1}}"#,
            Status::UpdateApp,
        ),
        (
            r#"{"id":1,"result":{"app":"Ardia","protocol":7,"minClientProtocol":4}}"#,
            Status::Ready,
        ),
        (
            r#"{"id":1,"result":{"app":"Ardia","protocol":4,"minClientProtocol":5}}"#,
            Status::InvalidReply,
        ),
        (r#"{"id":2,"error":{"code":"busy"}}"#, Status::InvalidReply),
        (
            r#"{"id":1,"result":{},"error":{"code":"busy"}}"#,
            Status::InvalidReply,
        ),
        ("not json", Status::InvalidReply),
    ];
    for (line, expected) in cases {
        assert_eq!(
            control::probe(|request, budget, buffer| {
                assert_eq!(
                    request,
                    b"{\"id\":1,\"method\":\"hello\",\"params\":{\"protocol\":4}}\n"
                );
                assert_eq!(budget, Duration::from_secs(2));
                exchange(line, buffer)
            }),
            expected
        );
    }
    assert_eq!(
        control::probe(|_, _, _| Ok(usize::MAX)),
        Status::InvalidReply
    );
    assert_eq!(
        control::probe(|_, _, buffer| {
            buffer[..READY.len()].copy_from_slice(READY.as_bytes());
            Ok(READY.len())
        }),
        Status::InvalidReply
    );
}

#[test]
fn io_errors_are_categories_only() {
    use io::ErrorKind::*;
    for (kind, status) in [
        (NotFound, Status::NotRunning),
        (ConnectionRefused, Status::NotRunning),
        (TimedOut, Status::TimedOut),
        (WouldBlock, Status::TimedOut),
        (PermissionDenied, Status::Refused),
        (Other, Status::Unavailable),
    ] {
        assert_eq!(
            control::probe(|_, _, _| Err(io::Error::new(kind, "/home/alice/ArdiaControl.sock"))),
            status
        );
    }
}

#[test]
fn report_never_copies_untrusted_text() -> Result<(), Box<dyn std::error::Error>> {
    let display = ScaleFactor::new(1.5).ok_or("scale")?;
    let text = TextScaleFactor::new(2.25).ok_or("text")?;
    for bits in 0..8 {
        let config = Config {
            cli_control: bits & 1 != 0,
            cli_private_windows: bits & 2 != 0,
            memory_saver: bits & 4 != 0,
        };
        let mut previous = None;
        for secret in [
            "/Users/sam/Library",
            "/home/me",
            "C:\\Users\\private",
            "user@example.com",
            "Bearer abc.def.ghi",
            "ready?token=x",
            "https://example.org/?secret=1",
            "ready\0private",
            "x".repeat(256).as_str(),
        ] {
            let snapshot = Snapshot::collect(
                config,
                display,
                text,
                secret.as_bytes(),
                |_, _, buf| {
                    assert!(config.cli_control);
                    exchange(&json!({"id":1,"result":{"app":"Ardia","version":secret,"protocol":4,"minClientProtocol":4}}).to_string(),buf)
                },
            );
            let report = snapshot.to_json()?;
            assert_eq!(
                serde_json::from_str::<serde_json::Value>(&report)?,
                json!({
                    "schemaVersion":1,"os":consts::OS,"arch":consts::ARCH,"displayScale":1.5,"textScale":2.25,
                    "config":{"cliControl":bits & 1 != 0,"cliPrivateWindows":bits & 2 != 0,"memorySaver":bits & 4 != 0},
                    "controlSocket":if config.cli_control {"ready"} else {"disabled"},
                    "extensionBridge":"unknown"
                })
            );
            if let Some(last) = previous.replace(report.clone()) {
                assert_eq!(report, last);
            }
        }
    }
    Ok(())
}

#[test]
fn bridge_accepts_only_whole_status_words() {
    use ExtensionBridge::*;
    for (word, status) in [
        ("ready", Ready),
        ("disabled", Disabled),
        ("disconnected", Disconnected),
        ("timedOut", TimedOut),
    ] {
        assert_eq!(ExtensionBridge::scrub(word.as_bytes()), status);
        for extra in 0..=u8::MAX {
            let mut bytes = word.as_bytes().to_vec();
            bytes.push(extra);
            assert_eq!(ExtensionBridge::scrub(&bytes), Unknown);
        }
    }
}
