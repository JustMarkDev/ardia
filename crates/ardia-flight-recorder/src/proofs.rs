use super::*;

fn check_overwrite(start: u64, schedule: [u8; 4], read_new: bool) {
    let slot = Slot::new();
    let (_, old) = position(start);
    let (_, new) = position(start.wrapping_add(CAPACITY as u64));
    let first = FlightEvent {
        timestamp_ns: 1,
        kind: EventKind::SpanBegin,
        arg0: 7,
        arg1: 8,
    };
    let second = FlightEvent {
        timestamp_ns: 2,
        kind: EventKind::SpanEnd,
        arg0: 9,
        arg1: 10,
    };
    assert!(slot.publish(old, first));
    let mut loads = schedule.into_iter();
    let result = slot.read(if read_new { new } else { old }, |word| {
        let phase = loads.next().unwrap_or(4);
        if phase >= 1 {
            slot.generation.store(WRITING, Release);
        }
        if phase >= 2 {
            slot.timestamp_ns.store(second.timestamp_ns, Release);
        }
        if phase >= 3 {
            slot.payload.store(second.payload(), Release);
        }
        if phase == 4 {
            slot.generation.store(new, Release);
        }
        word.load(Acquire)
    });
    assert!(result.is_none_or(|value| value == if read_new { second } else { first }));
}

#[test]
fn every_interleaving_of_four_stores_and_four_loads() {
    for a in 0..=4 {
        for b in a..=4 {
            for c in b..=4 {
                for d in c..=4 {
                    for read_new in [true, false] {
                        for start in [0, u64::MAX] {
                            check_overwrite(start, [a, b, c, d], read_new);
                        }
                    }
                }
            }
        }
    }
}

#[cfg(kani)]
#[kani::proof]
fn overwriting_any_slot_cannot_mix_two_records() {
    let [a, b, c, d]: [u8; 4] = kani::any();
    kani::assume(a <= b && b <= c && c <= d && d <= 4);
    check_overwrite(kani::any(), [a, b, c, d], kani::any());
}

#[cfg(kani)]
#[kani::proof]
fn wrap_preserves_bounds_and_causal_order() {
    let end: u64 = kani::any();
    let age: usize = kani::any();
    kani::assume(age >= 1 && age <= CAPACITY);
    let sequence = end.wrapping_sub(age as u64);
    let (index, generation) = position(sequence);
    assert!(index < CAPACITY);
    assert_eq!(index, (end as usize).wrapping_sub(age) % CAPACITY);
    assert_eq!(generation | index as u64, sequence);
    assert!(later(end, sequence));
    let (next, next_generation) = position(sequence.wrapping_add(1));
    assert_eq!(next, (index + 1) % CAPACITY);
    assert!(next_generation == generation || later(next_generation, generation));
    let (_, next_lap) = position(sequence.wrapping_add(CAPACITY as u64));
    assert!(later(next_lap, generation) && !later(generation, next_lap));
}

#[cfg(kani)]
#[kani::proof]
fn only_a_clock_code_and_two_numbers_round_trip() {
    let index: usize = kani::any();
    kani::assume(index < KINDS.len());
    let event = FlightEvent {
        timestamp_ns: kani::any(),
        kind: KINDS[index],
        arg0: kani::any(),
        arg1: kani::any(),
    };
    let FlightEvent {
        timestamp_ns,
        kind,
        arg0,
        arg1,
    } = event;
    let _: (u64, EventKind, u16, u16) = (timestamp_ns, kind, arg0, arg1);
    assert_eq!(
        FlightEvent::decode(timestamp_ns, event.payload()),
        Some(event)
    );
    assert_eq!(size_of::<EventKind>(), 1);
    assert_eq!(size_of::<FlightEvent>(), 16);
    assert!(!core::mem::needs_drop::<FlightEvent>());
    assert!(size_of::<FlightRecorder>() <= 64 * 1024);
}
