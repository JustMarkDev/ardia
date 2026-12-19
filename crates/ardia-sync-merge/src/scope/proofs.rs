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

#[kani::proof]
#[kani::unwind(18)]
fn record_selection_is_a_join() {
    fn select<'a>(a: &'a SyncRecord, b: &'a SyncRecord) -> &'a SyncRecord {
        if keeps_record(Some(a), &b.h) { a } else { b }
    }
    let make = |h: &str| SyncRecord {
        h: h.into(),
        v: if kani::any() {
            Value::Null
        } else {
            Value::Bool(true)
        },
        o: Default::default(),
    };
    let records = [
        make("000000001.0000.a"),
        make("000000001.0000.b"),
        make("000000001.0001.a"),
    ];
    let pick = || {
        let i = kani::any::<usize>();
        kani::assume(i < 3);
        &records[i]
    };
    let (a, b, c) = (pick(), pick(), pick());
    assert!(!keeps_record(None, &a.h));
    assert!(std::ptr::eq(select(a, a), a));
    assert!(std::ptr::eq(select(a, b), select(b, a)));
    assert!(std::ptr::eq(
        select(select(a, b), c),
        select(a, select(b, c))
    ));
    std::mem::forget(records);
}
