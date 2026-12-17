use parking_lot::Mutex;

use super::super::handshake::socket_config;
use super::*;

#[derive(Clone, Default)]
struct Gate {
    open: Arc<AtomicBool>,
    written: Arc<AtomicUsize>,
    bytes: Arc<Mutex<Vec<u8>>>,
}

impl Read for Gate {
    fn read(&mut self, _buf: &mut [u8]) -> std::io::Result<usize> {
        Err(std::io::ErrorKind::WouldBlock.into())
    }
}

impl Write for Gate {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        if !self.open.load(Ordering::Acquire) {
            return Err(std::io::ErrorKind::WouldBlock.into());
        }
        self.written.fetch_add(buf.len(), Ordering::AcqRel);
        self.bytes.lock().extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        if self.open.load(Ordering::Acquire) {
            Ok(())
        } else {
            Err(std::io::ErrorKind::WouldBlock.into())
        }
    }
}

#[test]
fn a_full_write_buffer_is_backpressure_and_never_closes_the_socket() {
    let gate = Gate::default();
    let mut socket = tungstenite::WebSocket::from_raw_socket(
        gate.clone(),
        tungstenite::protocol::Role::Client,
        Some(socket_config()),
    );
    let (outgoing, incoming) = channel();
    let queued = AtomicUsize::new(0);
    let message = "x".repeat(MAX_WS_SEND_MESSAGE_BYTES);
    let charge = Outgoing::Text(message.clone()).charge();
    for _ in 0..3 {
        outgoing.send(Outgoing::Text(message.clone())).unwrap();
        queued.fetch_add(charge, Ordering::AcqRel);
    }
    let mut outbox = Outbox::default();
    let control = SocketControl::default();
    assert_eq!(
        send_outgoing(&mut socket, 7, &incoming, &queued, &mut outbox, &control),
        None,
        "a full write buffer waits instead of closing"
    );
    assert!(
        outbox.pending.is_some(),
        "the message that didn't fit is kept"
    );
    assert!(
        queued.load(Ordering::Acquire) >= charge,
        "a message still waiting keeps its place in the send budget"
    );
    gate.open.store(true, Ordering::Release);
    for _ in 0..4 {
        assert_eq!(
            send_outgoing(&mut socket, 7, &incoming, &queued, &mut outbox, &control),
            None
        );
    }
    assert!(outbox.pending.is_none());
    assert!(!outbox.needs_flush);
    assert_eq!(queued.load(Ordering::Acquire), 0);
    assert!(gate.written.load(Ordering::Acquire) >= 3 * MAX_WS_SEND_MESSAGE_BYTES);
    drop(outgoing);
    assert_eq!(
        send_outgoing(&mut socket, 7, &incoming, &queued, &mut outbox, &control),
        Some(json!({ "id": 7, "code": 1000 }))
    );
}

#[test]
fn a_transient_write_flushes_without_another_message() {
    let gate = Gate::default();
    let mut socket = tungstenite::WebSocket::from_raw_socket(
        gate.clone(),
        tungstenite::protocol::Role::Client,
        Some(socket_config()),
    );
    let (outgoing, incoming) = channel();
    let queued = AtomicUsize::new(0);
    let msg = Outgoing::Text("hello".into());
    queued.fetch_add(msg.charge(), Ordering::AcqRel);
    outgoing.send(msg).unwrap();
    let mut outbox = Outbox::default();
    let control = SocketControl::default();
    assert_eq!(
        send_outgoing(&mut socket, 9, &incoming, &queued, &mut outbox, &control),
        None
    );
    assert!(outbox.pending.is_none());
    assert!(outbox.needs_flush);
    assert_eq!(queued.load(Ordering::Acquire), 0);
    assert_eq!(gate.written.load(Ordering::Acquire), 0);
    gate.open.store(true, Ordering::Release);
    assert_eq!(
        send_outgoing(&mut socket, 9, &incoming, &queued, &mut outbox, &control),
        None
    );
    assert!(!outbox.needs_flush);
    assert!(gate.written.load(Ordering::Acquire) >= 5);
}

#[test]
fn closing_a_stalled_websocket_keeps_its_slot_until_exit_and_hits_its_deadline() {
    let open = Open::default();
    let (outgoing, incoming) = channel();
    let queued = Arc::new(AtomicUsize::new(0));
    let control: Control = Arc::default();
    let id = open
        .add(Handle::Socket {
            outgoing: outgoing.clone(),
            queued: Arc::clone(&queued),
            control: Arc::clone(&control),
            ready: Arc::new(AtomicBool::new(true)),
        })
        .unwrap();

    let gate = Gate::default();
    let mut socket = tungstenite::WebSocket::from_raw_socket(
        gate,
        tungstenite::protocol::Role::Client,
        Some(socket_config()),
    );
    let message = "x".repeat(MAX_WS_SEND_MESSAGE_BYTES);
    let charge = Outgoing::Text(message.clone()).charge();
    for _ in 0..3 {
        outgoing.send(Outgoing::Text(message.clone())).unwrap();
        queued.fetch_add(charge, Ordering::AcqRel);
    }
    let mut outbox = Outbox::default();
    assert_eq!(
        send_outgoing(&mut socket, id, &incoming, &queued, &mut outbox, &control),
        None
    );
    assert!(outbox.pending.is_some());

    assert!(open.close_one_within(id, Duration::from_millis(20)));
    assert!(open.holds(id), "slot stays occupied until the worker exits");
    assert!(control.close_deadline.lock().is_some());
    assert!(!open.close_one(id), "duplicate close returns false");
    assert!(send_on(&open, &[json!(id), json!("late")]).is_err());

    let first = send_outgoing(&mut socket, id, &incoming, &queued, &mut outbox, &control);
    assert!(outbox.pending.is_none());
    let closed = if first.is_some() {
        first
    } else {
        std::thread::sleep(Duration::from_millis(30));
        send_outgoing(&mut socket, id, &incoming, &queued, &mut outbox, &control)
    };
    assert_eq!(closed, Some(json!({ "id": id, "code": 1000 })));
    open.remove(id);
    assert!(!open.holds(id));

    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let stop = Arc::new(AtomicBool::new(false));
    let trickling = Arc::clone(&stop);
    let server = std::thread::spawn(move || {
        let Ok((stream, _)) = listener.accept() else {
            return;
        };
        let Ok(ws) = tungstenite::accept(stream) else {
            return;
        };
        let mut raw = ws.into_inner();
        let header = [0x81u8, 126u8, 0x10u8, 0x00u8];
        if raw.write_all(&header).is_err() {
            return;
        }
        while !trickling.load(Ordering::Acquire) {
            if raw.write_all(b"a").is_err() {
                return;
            }
            std::thread::sleep(Duration::from_millis(15));
        }
    });
    let live = Arc::new(Open::default());
    let (tx, rx) = channel();
    let live_queued = Arc::new(AtomicUsize::new(0));
    let live_control: Control = Arc::default();
    let ready = Arc::new(AtomicBool::new(false));
    let live_id = live
        .add(Handle::Socket {
            outgoing: tx,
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
    std::thread::sleep(Duration::from_millis(60));
    let closing_at = Instant::now();
    assert!(live.close_one_within(live_id, Duration::from_millis(150)));
    assert!(!live.close_one_within(live_id, Duration::from_millis(150)));
    let outcome = worker.join().unwrap();
    let elapsed = closing_at.elapsed();
    stop.store(true, Ordering::Release);
    let _ = server.join();
    assert_eq!(outcome, json!({ "id": live_id, "code": 1000 }));
    assert!(!live.holds(live_id), "worker released its own slot");
    assert!(
        elapsed < Duration::from_secs(2),
        "trickling peer kept close worker alive for {elapsed:?}"
    );
}

#[test]
fn wait_outgoing_slice_never_overwrites_a_buffered_message_under_backpressure() {
    let gate = Gate::default();
    let mut socket = tungstenite::WebSocket::from_raw_socket(
        gate.clone(),
        tungstenite::protocol::Role::Client,
        Some(socket_config()),
    );
    let (outgoing, incoming) = channel();
    let queued = AtomicUsize::new(0);
    let big = "x".repeat(MAX_WS_SEND_MESSAGE_BYTES);
    let big_charge = Outgoing::Text(big.clone()).charge();
    for _ in 0..2 {
        queued.fetch_add(big_charge, Ordering::AcqRel);
        outgoing.send(Outgoing::Text(big.clone())).unwrap();
    }
    let mut outbox = Outbox::default();
    let control = SocketControl::default();
    assert_eq!(
        send_outgoing(&mut socket, 11, &incoming, &queued, &mut outbox, &control),
        None
    );
    assert!(outbox.pending.is_some());

    for label in ["first", "second"] {
        let msg = Outgoing::Text(label.into());
        queued.fetch_add(msg.charge(), Ordering::AcqRel);
        outgoing.send(msg).unwrap();
    }
    wait_outgoing_slice(&incoming, &mut outbox, Duration::from_millis(5), true);
    wait_outgoing_slice(&incoming, &mut outbox, Duration::from_millis(5), true);
    assert!(matches!(outbox.buffered, Some(Outgoing::Text(ref t)) if t == "first"));

    gate.open.store(true, Ordering::Release);
    for _ in 0..6 {
        assert_eq!(
            send_outgoing(&mut socket, 11, &incoming, &queued, &mut outbox, &control),
            None
        );
    }
    assert!(outbox.pending.is_none());
    assert!(outbox.buffered.is_none());
    assert!(!outbox.needs_flush);
    assert_eq!(queued.load(Ordering::Acquire), 0);

    let captured = gate.bytes.lock().clone();
    let mut server = tungstenite::WebSocket::from_raw_socket(
        std::io::Cursor::new(captured),
        tungstenite::protocol::Role::Server,
        Some(socket_config()),
    );
    let mut texts = Vec::new();
    while let Ok(frame) = server.read() {
        if let tungstenite::Message::Text(text) = frame {
            texts.push(text.to_string());
        }
    }
    assert_eq!(
        texts,
        vec![big.clone(), big, "first".into(), "second".into()]
    );
}
