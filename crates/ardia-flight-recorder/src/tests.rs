use super::*;

fn event(n: u64) -> FlightEvent {
    FlightEvent {
        timestamp_ns: n,
        kind: KINDS[n as usize % KINDS.len()],
        arg0: n as u16,
        arg1: !(n as u16),
    }
}

#[test]
fn tail_survives_multiple_laps_and_both_integer_wraps() {
    let ring = FlightRecorder::new();
    assert!(ring.snapshot_recent(1).is_empty());
    ring.next.store(u64::MAX - 3, Relaxed);
    for n in 0..(CAPACITY * 3) as u64 {
        assert!(ring.record(event(n)));
        if n < 10 {
            assert!(
                ring.snapshot_recent(7)
                    .iter()
                    .copied()
                    .eq((n.saturating_sub(6)..=n).map(event))
            );
        }
    }
    let end = (CAPACITY * 3) as u64;
    for limit in [0, 1, 256, CAPACITY, usize::MAX] {
        let tail = ring.snapshot_recent(limit);
        let start = end - limit.min(CAPACITY) as u64;
        assert!(tail.iter().copied().eq((start..end).map(event)));
    }
}

#[test]
fn an_interrupted_writer_does_not_block_other_writers_or_readers() {
    let ring = FlightRecorder::new();
    ring.slots[0].generation.store(WRITING, Release);
    assert!(!ring.record(event(0)));
    for n in 1..CAPACITY as u64 {
        assert!(ring.record(event(n)));
    }
    assert!(!ring.record(event(CAPACITY as u64)));
    let mut buf = [FlightEvent::default(); 1];
    assert_eq!(ring.snapshot_into(&mut buf), &[event(CAPACITY as u64 - 1)]);
    assert!(ring.record(event(CAPACITY as u64 + 1)));
    assert!(!ring.slots[1].publish(0, event(1)));
    assert_eq!(ring.snapshot_into(&mut buf), &[event(CAPACITY as u64 + 1)]);
}

#[test]
fn snapshots_keep_each_producers_order_and_payload() {
    let ring = FlightRecorder::new();
    std::thread::scope(|scope| {
        for producer in 0..4 {
            let ring = &ring;
            scope.spawn(move || {
                for counter in 1..=20_000 {
                    ring.record(event(counter * 4 + producer));
                }
            });
        }
        for _ in 0..256 {
            let mut last = [0; 4];
            let mut buf = [FlightEvent::default(); 256];
            for &entry in ring.snapshot_into(&mut buf) {
                let n = entry.timestamp_ns;
                assert_eq!(entry, event(n));
                let previous = &mut last[n as usize % 4];
                assert!(n > *previous);
                *previous = n;
            }
        }
    });
    assert_eq!(ring.snapshot_recent(256).len(), 256);
}

#[cfg(not(debug_assertions))]
#[test]
fn million_writes_under_100_ns_each() {
    let ring = FlightRecorder::new();
    let start = std::time::Instant::now();
    for n in 0..1_000_000 {
        assert!(core::hint::black_box(&ring).record(event(n)));
    }
    let ns = start.elapsed().as_nanos() as f64 / 1_000_000.0;
    std::println!(
        "1,000,000 writes, {ns:.2} ns/event, {} bytes",
        size_of::<FlightRecorder>()
    );
    assert!(ns < 100.0);
}

#[test]
fn the_five_second_window_is_anchored_to_the_stall_not_the_reader() {
    let ring = FlightRecorder::new();
    let at = 10_000_000_000;
    for n in [at - WINDOW_NS - 1, at - WINDOW_NS, at - 1, at, at + 1] {
        assert!(ring.record(event(n)));
    }
    let mut buf = [FlightEvent::default(); TAIL];
    assert_eq!(
        ring.recent_before(at, &mut buf),
        &[event(at - WINDOW_NS), event(at - 1), event(at)]
    );
    assert_eq!(ring.recent_before(at, &mut buf[..1]), &[event(at)]);
}
