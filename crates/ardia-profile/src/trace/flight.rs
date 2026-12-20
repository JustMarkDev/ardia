pub use ardia_flight_recorder::{ActionKind, EventKind, FlightEvent};
use ardia_flight_recorder::{FlightRecorder, TAIL};
use serde_json::{Value, json};

pub static RECORDER: FlightRecorder = FlightRecorder::new();

#[inline]
pub fn note(kind: EventKind, arg0: u16, arg1: u16) {
    if crate::ENABLED {
        RECORDER.record(FlightEvent {
            timestamp_ns: crate::now_ns(),
            kind,
            arg0,
            arg1,
        });
    }
}

#[derive(Clone, Copy)]
pub(crate) struct Tail {
    pub(crate) until_ns: u64,
    events: [FlightEvent; TAIL],
    len: usize,
}

impl Tail {
    pub(crate) fn capture(until_ns: u64) -> Self {
        let mut events = [FlightEvent::default(); TAIL];
        let len = RECORDER.recent_before(until_ns, &mut events).len();
        Self {
            until_ns,
            events,
            len,
        }
    }

    fn json(&self) -> Value {
        Value::Array(
            self.events[..self.len]
                .iter()
                .map(|event| {
                    json!({
                        "timestamp_ns": event.timestamp_ns,
                        "kind": format!("{:?}", event.kind),
                        "arg0": event.arg0,
                        "arg1": event.arg1,
                    })
                })
                .collect(),
        )
    }
}

pub fn profile() -> Value {
    let mut snapshot = crate::snapshot_json();
    snapshot["flight"] = Tail::capture(crate::now_ns()).json();
    if let Some(hang) = crate::recent_hangs().first() {
        snapshot["before_stall"] = crate::expect::before_stall(hang.at_ns).json();
    }
    snapshot
}

#[cfg(all(test, feature = "enabled"))]
#[test]
fn the_reporter_preserves_the_before_stall_tail_across_later_laps() {
    let _guard = crate::tests::GLOBALS
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    crate::record::reset_for_tests();
    crate::expect::reset_for_tests();
    let clock = crate::record::freeze_clock(10_000_000_000);
    let threshold = crate::record::HANG_EVENT_FLOOR_US;
    let check_stall = |us, crosses_period, queued| {
        note(EventKind::Action, ActionKind::Select as u16, 0);
        let stall = crate::now_ns();
        clock.advance(std::time::Duration::from_micros(us));
        if crosses_period {
            crate::record::period_began_at(crate::now_ns());
        }
        crate::record::note_stall(stall, us, "unattributed");
        assert!(
            crate::wait_report_wake(Some(std::time::Duration::ZERO)),
            "no reporter wake after {us} µs"
        );
        assert_eq!(crate::send_expectations(crate::now_ns()), 0);
        assert_eq!(
            crate::record::take_queued_hangs().len(),
            usize::from(queued)
        );
        for _ in 0..ardia_flight_recorder::CAPACITY {
            note(EventKind::FrameEnd, 0, 0);
        }
        let snapshot = profile();
        assert_eq!(snapshot["flight"][0]["kind"], "FrameEnd");
        assert!(
            snapshot["before_stall"]
                .as_array()
                .is_some_and(|events| events.iter().any(|event| event["kind"] == "Action"
                    && event["timestamp_ns"] == stall
                    && event["arg0"] == ActionKind::Select as u16))
        );
    };
    check_stall(crate::record::STALL_FLOOR_US, false, false);
    check_stall(threshold - 1, false, false);
    check_stall(threshold, true, false);
    for _ in 0..crate::record::MAX_HANG_EVENTS {
        check_stall(threshold, false, true);
    }
    check_stall(threshold, false, false);
}
