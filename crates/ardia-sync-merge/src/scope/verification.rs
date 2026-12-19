use super::*;
use serde_json::json;

#[test]
fn snapshot_counters_never_turn_into_zero() {
    for seq in [1, (1_u64 << 53) - 1, 1 << 53, (1 << 53) + 1, u64::MAX] {
        for (vv, origin) in [(1, seq), (seq, 1), (seq, seq)] {
            let payload = json!({"v":1,"kind":"snapshot","device":"d","at":0,"vv":{"d":vv},"seen":{},"records":{"k":{"v":null,"h":"000000000.0001.d","o":["d",origin]}}});
            let file = parse_sync_file(&payload.to_string());
            assert_eq!(file.is_some(), vv.max(origin) < (1 << 53));
            if let Some(SyncFile::Snapshot(snapshot)) = file {
                assert_eq!(snapshot.vv["d"], vv);
                assert_eq!(snapshot.records["k"].o.1, origin);
            }
        }
    }
}

#[test]
fn filling_the_last_sequence_gap_never_wraps() {
    for start in [0, u64::MAX - 3] {
        for code in 0..6usize.pow(3) {
            let mut state = ScopeState::default();
            state.vv.insert("a".into(), start);
            let mut applied = [false; 3];
            for step in 0..3 {
                let op = code / 6usize.pow(step) % 6;
                let i = op % 3;
                let seq = start + 1 + i as u64;
                if op < 3 {
                    mark_applied(&mut state, "a", seq);
                    applied[i] = true;
                } else {
                    raise_applied(&mut state, "a", seq);
                    applied[..=i].fill(true);
                }
                for (index, expected) in applied.iter().enumerate() {
                    assert_eq!(
                        is_applied(&state, ("a", start + 1 + index as u64)),
                        *expected
                    );
                }
                assert_eq!(
                    state.vv["a"],
                    start + applied.iter().take_while(|v| **v).count() as u64
                );
            }
        }
    }
}

#[test]
fn scope_ages_at_clock_extremes() {
    for now in [i64::MAX, i64::MIN, 0, 1] {
        for at in [i64::MIN, i64::MAX, 0, 1] {
            let mut state = ScopeState {
                pending_since: Some(IndexMap::from([("p".into(), at)])),
                ..Default::default()
            };
            let age = i128::from(now) - i128::from(at);
            assert_eq!(holds_back(&state, now, 1), age <= 1);
            state.damaged.insert("d".into(), at);
            note_file_health(
                &mut state,
                &[],
                &["d".into()],
                &[],
                &HashSet::from(["d".into()]),
                now,
                1,
            );
            assert_eq!(state.files.contains_key("d"), age > 1);
            state.files.insert(
                "log".into(),
                FileMeta {
                    d: "d".into(),
                    k: FileKind::Log,
                    s: Some(1),
                    vv: None,
                    at,
                    b: None,
                },
            );
            assert_eq!(
                !retired_by(
                    &state.files,
                    "s",
                    &BTreeMap::from([("d".into(), 1)]),
                    now,
                    1,
                    false
                )
                .is_empty(),
                age >= 1
            );
        }
    }
}

#[test]
fn tombstone_retention_spans_both_clock_limits() {
    for now in [
        i64::MIN,
        -MOST_CLOCK_LEAD - 1,
        -MOST_CLOCK_LEAD,
        0,
        1,
        i64::MAX,
    ] {
        for wall in [0, 1, i64::MAX] {
            for ttl in [0, 1, i64::MAX] {
                let age = i128::from(now) - i128::from(wall);
                assert_eq!(
                    drop_tombstone(now, wall, ttl),
                    age > i128::from(ttl) || -age > i128::from(MOST_CLOCK_LEAD)
                );
            }
        }
    }
}

#[test]
fn logs_converge_across_deletes_resurrections_and_duplicate_delivery() {
    for mask in 0..8 {
        let logs = [("a", 1, 0), ("b", 1, 0), ("a", 2, 1)].map(|(device, seq, counter)| {
            let rank = if device == "b" { 1 } else { 2 * counter };
            LogFile {
                v: 1,
                kind: "log".into(),
                device: device.into(),
                seq,
                at: 1,
                ops: vec![Op {
                    k: "bm:文".into(),
                    h: crate::format_hlc(1, counter, device),
                    v: if mask & (1 << rank) == 0 {
                        Value::Null
                    } else {
                        json!(rank)
                    },
                }],
            }
        });
        for code in 0..3usize.pow(4) {
            let mut state = ScopeState::default();
            let mut clock = Clock::with_now("c", None, || 1);
            let mut winner = 0;
            for step in 0..4 {
                let index = code / 3usize.pow(step) % 3;
                winner = winner.max(index);
                ingest_log(&mut state, &logs[index], &mut clock, &mut IndexSet::new());
                let best = &logs[winner].ops[0];
                assert_eq!(state.records["bm:文"].h, best.h);
                assert_eq!(
                    state.visible("bm:").get("bm:文"),
                    (!best.v.is_null()).then_some(&best.v)
                );
            }
            let restored = ScopeState::from_value(&state.to_value()).unwrap();
            assert!(state.same_rest(&restored));
            assert_eq!(state.records, restored.records);
        }
    }
}
