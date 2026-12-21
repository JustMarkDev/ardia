use std::collections::VecDeque;
use std::io::{ErrorKind, Read};
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::sync::Arc;
use std::time::{Duration, Instant};

use super::handshake_io::Readiness;
use super::{AUTH_WINDOW, HandshakeSlot, MAX_WAITING, Shared, Waiting};

struct Frozen {
    shared: Arc<Shared>,
    listener: TcpListener,
    next: u64,
    slots: VecDeque<HandshakeSlot>,
    clients: Vec<TcpStream>,
}

impl Frozen {
    fn new() -> Frozen {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        Frozen {
            shared: Arc::new(Shared::new("frozen", port, Arc::new(|_| {}))),
            listener,
            next: 1,
            slots: VecDeque::new(),
            clients: Vec::new(),
        }
    }

    fn wait_silently(&mut self, slot: HandshakeSlot) {
        let client = TcpStream::connect((Ipv4Addr::LOCALHOST, self.shared.port)).unwrap();
        let (server, _) = self.listener.accept().unwrap();
        self.shared.waiting.lock().insert(
            self.next,
            Waiting {
                deadline: Instant::now() + AUTH_WINDOW,
                stream: server,
                slot: Arc::clone(&slot.held),
                wake: Arc::clone(&slot.wake),
            },
        );
        self.next += 1;
        self.slots.push_back(slot);
        self.clients.push(client);
    }

    fn handshakes(&self) -> usize {
        *self.shared.handshakes.lock()
    }
}

#[test]
fn evicting_a_silent_handshake_frees_its_slot_before_its_thread_ever_runs() {
    let mut bridge = Frozen::new();
    for _ in 0..MAX_WAITING {
        let slot = HandshakeSlot::acquire(&bridge.shared).expect("a free slot");
        bridge.wait_silently(slot);
    }
    assert_eq!(bridge.handshakes(), MAX_WAITING);
    for round in 0..3 * MAX_WAITING {
        let slot = HandshakeSlot::acquire(&bridge.shared).unwrap_or_else(|| {
            panic!("round {round}: a full bridge refused a newcomer while every evicted handshake thread was still asleep")
        });
        assert_eq!(bridge.handshakes(), MAX_WAITING, "round {round}");
        assert_eq!(
            bridge.shared.waiting.lock().len(),
            MAX_WAITING - 1,
            "round {round}: exactly the oldest was evicted"
        );
        bridge.wait_silently(slot);
    }
    let evicted = 3 * MAX_WAITING;
    for dropped in 1..=bridge.slots.len() {
        drop(bridge.slots.pop_front());
        let live = if dropped <= evicted {
            MAX_WAITING
        } else {
            MAX_WAITING - (dropped - evicted)
        };
        assert_eq!(
            bridge.handshakes(),
            live,
            "slot {dropped}: a late thread exit never frees a slot twice"
        );
    }
    assert_eq!(bridge.handshakes(), 0);
}

#[test]
fn an_expired_handshake_frees_its_slot_at_once() {
    let mut bridge = Frozen::new();
    for _ in 0..MAX_WAITING {
        let slot = HandshakeSlot::acquire(&bridge.shared).expect("a free slot");
        bridge.wait_silently(slot);
    }
    for entry in bridge.shared.waiting.lock().values_mut() {
        entry.deadline = Instant::now();
    }
    assert_eq!(super::expire(&bridge.shared), None);
    assert_eq!(bridge.handshakes(), 0);
    let fresh = HandshakeSlot::acquire(&bridge.shared).expect("the expired slots are free");
    assert_eq!(bridge.handshakes(), 1);
    bridge.slots.clear();
    assert_eq!(
        bridge.handshakes(),
        1,
        "the expired handshakes' threads ending frees nothing twice"
    );
    drop(fresh);
    assert_eq!(bridge.handshakes(), 0);
}

fn served_pair() -> (TcpStream, mio::net::TcpStream) {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let client = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
    let (server, _) = listener.accept().unwrap();
    server.set_nonblocking(true).unwrap();
    (client, mio::net::TcpStream::from_std(server))
}

fn wakes_while_quiet(readiness: &mut Readiness, stream: &mut mio::net::TcpStream) -> usize {
    (0..8)
        .filter(|_| {
            let mut byte = [0u8; 1];
            let read = stream.read(&mut byte);
            assert_eq!(read.unwrap_err().kind(), ErrorKind::WouldBlock);
            readiness.wait(Some(Instant::now() + Duration::from_millis(15)))
        })
        .count()
}

#[test]
fn a_silent_socket_never_wakes_its_handshake_wait() {
    let (_client, mut stream) = served_pair();
    let (mut readiness, _wake) = Readiness::register(&mut stream).unwrap();
    assert_eq!(
        wakes_while_quiet(&mut readiness, &mut stream),
        0,
        "an idle socket reported readiness with nothing to read, so its thread spins"
    );
}

#[test]
fn a_blocked_flush_resumes_once_the_peer_reads_and_then_rests() {
    let (mut client, mut stream) = served_pair();
    let (mut readiness, _wake) = Readiness::register(&mut stream).unwrap();
    let mut socket =
        tungstenite::WebSocket::from_raw_socket(stream, tungstenite::protocol::Role::Server, None);
    let chunk = tungstenite::Message::binary(vec![7u8; 64 * 1024]);
    let blocked = (0..4096).any(|_| match socket.send(chunk.clone()) {
        Ok(()) => false,
        Err(tungstenite::Error::Io(error)) => error.kind() == ErrorKind::WouldBlock,
        Err(error) => panic!("{error}"),
    });
    assert!(blocked, "the peer's receive window never filled");
    let drain = std::thread::spawn(move || {
        let mut sink = vec![0u8; 256 * 1024];
        while client.read(&mut sink).is_ok_and(|read| read > 0) {}
    });
    assert!(
        readiness.flush(&mut socket, Instant::now() + Duration::from_secs(10)),
        "the flush waited for a writable socket it never watched"
    );
    assert_eq!(
        wakes_while_quiet(&mut readiness, socket.get_mut()),
        0,
        "the socket kept watching for writes after the flush"
    );
    drop(socket);
    drain.join().unwrap();
}

#[test]
fn shutting_a_waiting_handshake_wakes_its_thread_even_when_the_shutdown_is_silent() {
    let bridge = Frozen::new();
    let (_client, mut stream) = served_pair();
    let (mut readiness, wake) = Readiness::register(&mut stream).unwrap();
    let wake = Arc::new(wake);
    let slot = HandshakeSlot::acquire(&bridge.shared).expect("a free slot");
    assert!(slot.wake_on_shut(&wake), "a fresh handshake isn't shut yet");
    let (other, _other_server) = served_pair();
    let silent = Waiting {
        deadline: Instant::now() + AUTH_WINDOW,
        stream: other,
        slot: Arc::clone(&slot.held),
        wake: Arc::clone(&slot.wake),
    };
    silent.shut(&bridge.shared);
    assert!(
        readiness.wait(Some(Instant::now() + Duration::from_secs(2))),
        "a handshake thread slept through the shutdown that should end it"
    );
    let late = HandshakeSlot::acquire(&bridge.shared).expect("a free slot");
    let (late_stream, _late_server) = served_pair();
    let late_entry = Waiting {
        deadline: Instant::now() + AUTH_WINDOW,
        stream: late_stream,
        slot: Arc::clone(&late.held),
        wake: Arc::clone(&late.wake),
    };
    late_entry.shut(&bridge.shared);
    assert!(
        !late.wake_on_shut(&wake),
        "a thread that starts after its handshake was shut must stop at once"
    );
}
