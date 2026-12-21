use super::*;

#[kani::proof]
fn accepted_counts_decode_exactly() {
    let seq = kani::any::<u64>();
    let value = Value::from(seq);
    assert!(!is_count(&value) || count_of(&value) == Some(seq));
}

#[kani::proof]
#[kani::unwind(4)]
fn gap_closure_does_not_wrap() {
    let top = kani::any::<u64>();
    let a = kani::any::<u64>();
    let b = kani::any::<u64>();
    let (end, taken) = contiguous(top, &[a, b]);
    assert_eq!(end.checked_sub(top), Some(taken as u64));
    assert_eq!(taken >= 1, a.checked_sub(top) == Some(1));
    assert_eq!(taken == 2, taken >= 1 && b.checked_sub(a) == Some(1));
}

#[kani::proof]
fn tombstone_age_matches_wide_arithmetic() {
    let now = kani::any::<i64>();
    let wall = kani::any::<i64>();
    kani::assume(wall >= 0);
    let ttl = kani::any::<i64>();
    let age = i128::from(now) - i128::from(wall);
    assert_eq!(
        drop_tombstone(now, wall, ttl),
        age > i128::from(ttl) || -age > i128::from(MOST_CLOCK_LEAD)
    );
}

fn select<'a>(a: &'a SyncRecord, b: &'a SyncRecord) -> &'a SyncRecord {
    if keeps_record(Some(a), b) { a } else { b }
}

fn record(stamp: &str, device: &str) -> SyncRecord {
    SyncRecord {
        h: stamp.into(),
        v: if kani::any() {
            Value::Null
        } else {
            Value::Bool(kani::any())
        },
        o: (device.into(), kani::any()),
    }
}

#[kani::proof]
#[kani::unwind(4)]
fn record_selection_is_a_join() {
    let write = || {
        let suffix = match kani::any::<u8>() {
            0 => "a",
            1 => "b",
            _ => "c",
        };
        record(suffix, if kani::any() { "a" } else { "b" })
    };
    let records = [write(), write(), write()];
    let [a, b, c] = &records;
    kani::assume(a.o != b.o && a.o != c.o && b.o != c.o);
    assert!(!keeps_record(None, a));
    assert!(std::ptr::eq(select(a, a), a));
    assert!(std::ptr::eq(select(a, b), select(b, a)));
    assert!(std::ptr::eq(
        select(select(a, b), c),
        select(a, select(b, c))
    ));
    std::mem::forget(records);
}

#[kani::proof]
#[kani::unwind(18)]
fn equal_stamps_keep_deletions_before_comparing_sequence_numbers() {
    let a = record("000000001.0000.a", "a");
    let b = record("000000001.0000.a", "a");
    let winner = select(&a, &b);
    assert_eq!(winner.v.is_null(), a.v.is_null() || b.v.is_null());
    if a.v.is_null() == b.v.is_null() {
        assert_eq!(winner.o.1, a.o.1.max(b.o.1));
    }
    std::mem::forget((a, b));
}
