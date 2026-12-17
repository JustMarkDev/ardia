mod backpressure;

use std::time::Duration;

use super::super::{
    MAX_WS_SEND_MESSAGE_BYTES, MAX_WS_SEND_QUEUE_BYTES, MAX_WS_WRITE_BUFFER_BYTES,
    WS_MESSAGE_OVERHEAD, WS_MESSAGE_TOO_BIG, send_on,
};
use super::*;

#[test]
fn teardown_ends_a_websocket_stuck_on_a_silent_server_at_once() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let (accepted, held) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        if let Ok((stream, _)) = listener.accept() {
            let _ = accepted.send(stream);
        }
    });
    let open = Arc::new(Open::default());
    let control: Control = Arc::default();
    let (outgoing, _incoming) = channel();
    let id = open
        .add(Handle::Socket {
            outgoing,
            queued: Arc::new(AtomicUsize::new(0)),
            control: Arc::clone(&control),
            ready: Arc::new(AtomicBool::new(false)),
        })
        .unwrap();
    let url = url::Url::parse(&format!("ws://127.0.0.1:{port}/socket")).unwrap();
    let dialer = {
        let open = Arc::clone(&open);
        let control = Arc::clone(&control);
        std::thread::spawn(move || {
            let started = std::time::Instant::now();
            let deadline = std::time::Instant::now() + HANDSHAKE_TIMEOUT;
            let outcome = connect_socket(
                &url,
                &[],
                &control,
                &open.dials,
                &|| open.holds(id),
                deadline,
            );
            (outcome.err(), started.elapsed())
        })
    };
    let _server_side = held
        .recv_timeout(Duration::from_secs(10))
        .expect("the silent server accepted");
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    while control.stream.lock().is_none() {
        assert!(std::time::Instant::now() < deadline, "never connected");
        std::thread::sleep(Duration::from_millis(5));
    }
    std::thread::sleep(Duration::from_millis(100));
    let closing = std::time::Instant::now();
    assert_eq!(open.close_all(), 1);
    assert!(closing.elapsed() < Duration::from_millis(500));
    let (failed, took) = dialer.join().unwrap();
    assert!(failed.is_some(), "the handshake can't succeed");
    assert!(
        took < Duration::from_secs(5),
        "the handshake was cut after {took:?}, not left to its {HANDSHAKE_TIMEOUT:?} timeout"
    );
}

#[test]
fn a_websocket_closed_before_it_connects_never_starts_its_handshake() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let control: Control = Arc::default();
    let url = url::Url::parse(&format!("ws://127.0.0.1:{port}/")).unwrap();
    let started = std::time::Instant::now();
    let deadline = std::time::Instant::now() + HANDSHAKE_TIMEOUT;
    let dials = Arc::new(AtomicUsize::new(0));
    let outcome = connect_socket(&url, &[], &control, &dials, &|| false, deadline);
    assert_eq!(outcome.err().as_deref(), Some("the WebSocket was closed"));
    assert!(started.elapsed() < Duration::from_secs(5));
    drop(listener);
}

#[test]
fn a_websocket_send_buffer_caps_queued_bytes() {
    let open = Open::default();
    let (outgoing, incoming) = channel();
    let queued = Arc::new(AtomicUsize::new(0));
    let id = open
        .add(Handle::Socket {
            outgoing,
            queued: Arc::clone(&queued),
            control: Arc::default(),
            ready: Arc::new(AtomicBool::new(true)),
        })
        .unwrap();
    let chunk = "x".repeat(MAX_WS_SEND_MESSAGE_BYTES - WS_MESSAGE_OVERHEAD);
    for _ in 0..MAX_WS_SEND_QUEUE_BYTES / MAX_WS_SEND_MESSAGE_BYTES {
        send_on(&open, &[json!(id), json!(chunk)]).unwrap();
    }
    assert_eq!(queued.load(Ordering::Acquire), MAX_WS_SEND_QUEUE_BYTES);
    let overflow = send_on(&open, &[json!(id), json!("y")]);
    assert!(overflow.is_err(), "exceeding send queue cap must reject");
    assert_eq!(queued.load(Ordering::Acquire), MAX_WS_SEND_QUEUE_BYTES);
    let first = incoming.recv().unwrap();
    queued.fetch_sub(first.charge(), Ordering::AcqRel);
    send_on(&open, &[json!(id), json!("y")]).unwrap();
}

#[test]
fn an_oversized_websocket_message_is_refused_without_closing_the_socket() {
    const {
        assert!(MAX_WS_SEND_MESSAGE_BYTES + WS_MESSAGE_OVERHEAD + 14 < MAX_WS_WRITE_BUFFER_BYTES);
    }
    let open = Open::default();
    let (outgoing, incoming) = channel();
    let queued = Arc::new(AtomicUsize::new(0));
    let id = open
        .add(Handle::Socket {
            outgoing,
            queued: Arc::clone(&queued),
            control: Arc::default(),
            ready: Arc::new(AtomicBool::new(true)),
        })
        .unwrap();
    let too_big = "x".repeat(MAX_WS_SEND_MESSAGE_BYTES + 1);
    assert_eq!(
        send_on(&open, &[json!(id), json!(too_big)]),
        Err(WS_MESSAGE_TOO_BIG.to_owned())
    );
    let too_big_binary =
        base64::engine::general_purpose::STANDARD.encode(vec![0u8; MAX_WS_SEND_MESSAGE_BYTES + 1]);
    assert_eq!(
        send_on(
            &open,
            &[json!(id), json!(too_big_binary), json!({ "binary": true })]
        ),
        Err(WS_MESSAGE_TOO_BIG.to_owned())
    );
    assert_eq!(queued.load(Ordering::Acquire), 0, "nothing was reserved");
    assert!(incoming.try_recv().is_err(), "nothing was queued");
    assert!(open.holds(id), "the socket stays open");
    let largest = "x".repeat(MAX_WS_SEND_MESSAGE_BYTES);
    send_on(&open, &[json!(id), json!(largest)]).unwrap();
    assert!(
        matches!(incoming.try_recv(), Ok(Outgoing::Text(text)) if text.len() == MAX_WS_SEND_MESSAGE_BYTES)
    );
}

#[test]
fn closing_an_in_flight_write_exits_at_the_deadline_with_code_1000() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let stop = Arc::new(AtomicBool::new(false));
    let draining = Arc::clone(&stop);
    let (seen_tx, seen_rx) = std::sync::mpsc::sync_channel(1);
    let server = std::thread::spawn(move || {
        let Ok((stream, _)) = listener.accept() else {
            return;
        };
        let Ok(ws) = tungstenite::accept(stream) else {
            return;
        };
        let mut raw = ws.into_inner();
        let _ = raw.set_read_timeout(Some(Duration::from_millis(50)));
        let mut byte = [0u8; 1];
        let mut notified = false;
        while !draining.load(Ordering::Acquire) {
            match raw.read(&mut byte) {
                Ok(0) => return,
                Ok(_) => {
                    if !notified {
                        let _ = seen_tx.try_send(());
                        notified = true;
                    }
                    std::thread::sleep(Duration::from_millis(25));
                }
                Err(error)
                    if matches!(
                        error.kind(),
                        std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                    ) => {}
                Err(_) => return,
            }
        }
    });
    let live = Arc::new(Open::default());
    let (tx, rx) = channel();
    let live_queued = Arc::new(AtomicUsize::new(0));
    let live_control: Control = Arc::default();
    let ready = Arc::new(AtomicBool::new(false));
    let live_id = live
        .add(Handle::Socket {
            outgoing: tx.clone(),
            queued: Arc::clone(&live_queued),
            control: Arc::clone(&live_control),
            ready: Arc::clone(&ready),
        })
        .unwrap();
    let url = url::Url::parse(&format!("ws://127.0.0.1:{port}/")).unwrap();
    let live_socket = connect_socket(
        &url,
        &[],
        &live_control,
        &live.dials,
        &|| live.holds(live_id),
        Instant::now() + HANDSHAKE_TIMEOUT,
    )
    .unwrap();
    ready.store(true, Ordering::Release);
    let payload = "w".repeat(MAX_WS_SEND_MESSAGE_BYTES);
    let charge = Outgoing::Text(payload.clone()).charge();
    for _ in 0..24 {
        live_queued.fetch_add(charge, Ordering::AcqRel);
        tx.send(Outgoing::Text(payload.clone())).unwrap();
    }
    let initial_queued = live_queued.load(Ordering::Acquire);
    let worker = {
        let kept = Arc::clone(&live);
        let control = Arc::clone(&live_control);
        let queued = Arc::clone(&live_queued);
        std::thread::spawn(move || {
            let outcome = run_socket_pump(
                live_id,
                live_socket,
                &rx,
                &queued,
                &control,
                &|| true,
                &|_| {},
            );
            kept.remove(live_id);
            cut(&control);
            outcome
        })
    };
    seen_rx
        .recv_timeout(Duration::from_secs(5))
        .expect("server started reading the in-flight write");
    let wait_started = Instant::now();
    while live_queued.load(Ordering::Acquire) == initial_queued
        && wait_started.elapsed() < Duration::from_secs(2)
    {
        std::thread::sleep(Duration::from_millis(5));
    }
    let remaining = live_queued.load(Ordering::Acquire);
    assert!(
        remaining > 0 && remaining < initial_queued,
        "write should be stalled mid-burst under backpressure (remaining={remaining}, initial={initial_queued})"
    );
    let budget = Duration::from_millis(200);
    let closing_at = Instant::now();
    assert!(live.close_one_within(live_id, budget));
    let outcome = worker.join().unwrap();
    let elapsed = closing_at.elapsed();
    stop.store(true, Ordering::Release);
    let _ = server.join();
    assert_eq!(outcome, json!({ "id": live_id, "code": 1000 }));
    assert!(!live.holds(live_id), "worker released its own slot");
    assert!(
        elapsed < budget * 4,
        "slow-draining write kept close worker alive for {elapsed:?} (budget {budget:?})"
    );
}

#[test]
fn empty_websocket_messages_still_fill_the_send_buffer() {
    let open = Open::default();
    let (outgoing, _incoming) = channel();
    let queued = Arc::new(AtomicUsize::new(0));
    let id = open
        .add(Handle::Socket {
            outgoing,
            queued: Arc::clone(&queued),
            control: Arc::default(),
            ready: Arc::new(AtomicBool::new(true)),
        })
        .unwrap();
    let mut accepted = 0;
    while send_on(&open, &[json!(id), json!("")]).is_ok() {
        accepted += 1;
        assert!(
            accepted <= MAX_WS_SEND_QUEUE_BYTES / WS_MESSAGE_OVERHEAD,
            "empty messages flood the queue for free"
        );
    }
    assert_eq!(accepted, MAX_WS_SEND_QUEUE_BYTES / WS_MESSAGE_OVERHEAD);
    assert_eq!(queued.load(Ordering::Acquire), MAX_WS_SEND_QUEUE_BYTES);
    assert!(
        send_on(&open, &[json!(id), json!(""), json!({ "binary": true })]).is_err(),
        "empty binary messages are charged too"
    );
}

#[test]
fn a_trickling_server_cannot_stretch_the_handshake_past_its_deadline() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let stop = Arc::new(AtomicBool::new(false));
    let trickling = Arc::clone(&stop);
    std::thread::spawn(move || {
        let Ok((mut stream, _)) = listener.accept() else {
            return;
        };
        let mut request = [0u8; 4096];
        let _ = stream.read(&mut request);
        let _ = stream.write_all(b"HTTP/1.1 101 Switching Protocols\r\n");
        while !trickling.load(Ordering::Acquire) {
            if stream.write_all(b"X-Pad: a\r\n").is_err() {
                return;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    });
    let control: Control = Arc::default();
    let url = url::Url::parse(&format!("ws://127.0.0.1:{port}/")).unwrap();
    let started = std::time::Instant::now();
    let deadline = started + Duration::from_millis(700);
    let dials = Arc::new(AtomicUsize::new(0));
    let outcome = connect_socket(&url, &[], &control, &dials, &|| true, deadline);
    let took = started.elapsed();
    stop.store(true, Ordering::Release);
    assert!(outcome.is_err(), "the handshake never completes");
    assert!(
        took < Duration::from_secs(3),
        "the handshake ran for {took:?}, past its shared deadline"
    );
}
