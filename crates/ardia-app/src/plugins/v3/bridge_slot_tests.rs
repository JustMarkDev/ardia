use std::collections::VecDeque;
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::sync::Arc;
use std::time::Instant;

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
