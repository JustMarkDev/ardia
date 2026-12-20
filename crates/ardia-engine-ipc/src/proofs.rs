use crate::epoch::{EngineEpoch, EpochFence};
use crate::frame::{HEADER_LEN, MAX_PAYLOAD_LEN, decode_frame};
use crate::message::{EngineMessage, ShellMessage};
use crate::supervisor::{
    Supervisor, SupervisorAction, SupervisorConfig, SupervisorInput, SupervisorState,
};
use crate::surface::SurfaceHandle;
use crate::wire::{Cursor, Out};

const FENCE_STEPS: usize = 6;

#[kani::proof]
#[kani::unwind(8)]
fn epoch_fence_never_admits_an_epoch_older_than_one_already_seen() {
    let mut fence = EpochFence::default();
    let mut highest_seen = EngineEpoch::NONE;
    let mut last_admitted = EngineEpoch::NONE;
    for _ in 0..FENCE_STEPS {
        let epoch = EngineEpoch(kani::any());
        if kani::any() {
            let advanced = fence.observe(epoch);
            assert_eq!(advanced, epoch > highest_seen);
            if epoch > highest_seen {
                highest_seen = epoch;
            }
        } else {
            let admitted = fence.admit(epoch).admitted();
            if epoch < highest_seen || epoch == EngineEpoch::NONE {
                assert!(!admitted);
            } else {
                assert!(admitted);
                assert!(epoch >= last_admitted);
                last_admitted = epoch;
                highest_seen = epoch;
            }
        }
        assert_eq!(fence.current(), highest_seen);
    }
}

fn small_config() -> SupervisorConfig {
    SupervisorConfig {
        heartbeat_interval_ms: 2,
        hang_timeout_ms: 5,
        startup_timeout_ms: 7,
        shutdown_grace_ms: 3,
        backoff_base_ms: 1,
        backoff_max_ms: 4,
        stable_after_ms: 6,
        max_consecutive_restarts: 2,
    }
}

fn any_input(epoch: EngineEpoch) -> SupervisorInput {
    let other = EngineEpoch(kani::any_where(|value: &u64| *value < 6));
    match kani::any::<u8>() % 6 {
        0 => SupervisorInput::Start,
        1 => SupervisorInput::Alive { epoch },
        2 => SupervisorInput::Exited { epoch },
        3 => SupervisorInput::Alive { epoch: other },
        4 => SupervisorInput::Exited { epoch: other },
        _ => SupervisorInput::Tick,
    }
}

#[kani::proof]
#[kani::unwind(10)]
fn the_supervisor_stays_bounded_and_monotone_under_any_input() {
    let config = small_config();
    let mut supervisor = Supervisor::new(config);
    let mut now: u64 = kani::any();
    let mut last_epoch = supervisor.epoch();
    for _ in 0..8 {
        let delta: u64 = kani::any_where(|delta: &u64| *delta <= 10);
        now = now.saturating_add(delta);
        let action = supervisor.step(now, any_input(supervisor.epoch()));
        assert!(supervisor.epoch() >= last_epoch);
        if let SupervisorAction::Spawn { epoch } = action {
            assert!(epoch > last_epoch);
            assert_eq!(epoch, supervisor.epoch());
        }
        if let SupervisorAction::Kill { epoch, .. }
        | SupervisorAction::SendHeartbeat { epoch }
        | SupervisorAction::RequestShutdown { epoch } = action
        {
            assert_eq!(epoch, supervisor.epoch());
        }
        assert!(supervisor.consecutive_restarts() <= config.max_consecutive_restarts);
        if let SupervisorState::Restarting { until_ms } = supervisor.state() {
            assert!(until_ms.saturating_sub(now) <= config.backoff_max_ms);
        }
        last_epoch = supervisor.epoch();
    }
}

#[kani::proof]
#[kani::unwind(10)]
fn shutdown_from_any_reachable_state_stops_within_the_grace_period_and_never_spawns_again() {
    let config = small_config();
    let mut supervisor = Supervisor::new(config);
    let mut now: u64 = kani::any_where(|now: &u64| *now < 1_000);
    for _ in 0..5 {
        now += kani::any_where(|delta: &u64| *delta <= 10);
        supervisor.step(now, any_input(supervisor.epoch()));
    }
    supervisor.step(now, SupervisorInput::Shutdown);
    let epoch_at_shutdown = supervisor.epoch();
    for _ in 0..3 {
        let action = supervisor.step(now, any_input(supervisor.epoch()));
        assert!(!matches!(action, SupervisorAction::Spawn { .. }));
    }
    let action = supervisor.step(now + config.shutdown_grace_ms, SupervisorInput::Tick);
    assert!(!matches!(action, SupervisorAction::Spawn { .. }));
    assert!(supervisor.state().is_terminal());
    assert_eq!(supervisor.epoch(), epoch_at_shutdown);
}

#[kani::proof]
fn backoff_never_overflows() {
    let config = SupervisorConfig {
        backoff_base_ms: kani::any(),
        backoff_max_ms: kani::any(),
        ..small_config()
    };
    let delay = config.backoff_ms(kani::any());
    assert!(delay <= config.backoff_max_ms);
}

const DECODE_LEN: usize = 14;

#[kani::proof]
#[kani::unwind(16)]
fn the_frame_decoder_never_panics_or_reads_past_its_input() {
    let bytes: [u8; DECODE_LEN] = kani::any();
    let len: usize = kani::any_where(|len: &usize| *len <= DECODE_LEN);
    let input = &bytes[..len];
    if let Ok(Some((frame, used))) = decode_frame(input) {
        assert!(used <= input.len());
        assert_eq!(used, HEADER_LEN + frame.payload.len());
        assert!(frame.payload.len() <= MAX_PAYLOAD_LEN);
    }
}

const TEXT_LEN: usize = 7;

#[kani::proof]
#[kani::unwind(9)]
fn text_decoding_never_panics_or_reads_past_its_input() {
    let bytes: [u8; TEXT_LEN] = kani::any();
    let len: usize = kani::any_where(|len: &usize| *len <= TEXT_LEN);
    let mut cursor = Cursor::new(&bytes[..len]);
    if let Ok(text) = cursor.text() {
        assert!(text.len() + 4 <= len);
    }
}

const HANDLE_LEN: usize = 38;

#[kani::proof]
#[kani::unwind(66)]
fn surface_handle_decoding_never_panics_and_round_trips() {
    let bytes: [u8; HANDLE_LEN] = kani::any();
    let len: usize = kani::any_where(|len: &usize| *len <= HANDLE_LEN);
    let mut cursor = Cursor::new(&bytes[..len]);
    if let Ok(handle) = SurfaceHandle::decode(&mut cursor) {
        let mut out = Out::new();
        handle.encode(&mut out);
        assert!(out.bytes.len() <= len);
        assert_eq!(&out.bytes[..], &bytes[..out.bytes.len()]);
    }
}

const MESSAGE_LEN: usize = 19;

#[kani::proof]
#[kani::unwind(4)]
fn engine_message_decoding_never_panics() {
    let bytes: [u8; MESSAGE_LEN] = kani::any();
    let len: usize = kani::any_where(|len: &usize| *len <= MESSAGE_LEN);
    let _ = EngineMessage::decode(kani::any(), &bytes[..len]);
}

#[kani::proof]
#[kani::unwind(4)]
fn shell_message_decoding_never_panics() {
    let bytes: [u8; MESSAGE_LEN] = kani::any();
    let len: usize = kani::any_where(|len: &usize| *len <= MESSAGE_LEN);
    let _ = ShellMessage::decode(kani::any(), &bytes[..len]);
}
