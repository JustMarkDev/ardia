use crate::system_state::SystemState;

pub(crate) const CAN_FORCE_LOW_POWER: bool = false;

pub fn trim_process_memory(_engine_trimmed: bool) {}

pub fn read() -> SystemState {
    SystemState::default()
}

pub(crate) fn start_notifications() -> bool {
    false
}
