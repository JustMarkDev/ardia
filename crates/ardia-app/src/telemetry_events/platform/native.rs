use crate::telemetry_events::PrewarmRecord;
use crate::telemetry_events::platform::Graphics;

pub fn running_image_uuid() -> Option<String> {
    None
}

pub(crate) fn thermal_state() -> Option<&'static str> {
    None
}

pub(crate) fn pressure_level() -> Option<i64> {
    None
}

pub(crate) fn chip() -> Option<String> {
    None
}

pub(crate) fn graphics() -> Option<Graphics> {
    None
}

pub(crate) fn update_prewarm() -> Option<PrewarmRecord> {
    None
}

pub(crate) fn cpu_and_wakeups() -> Option<(f64, f64)> {
    None
}
