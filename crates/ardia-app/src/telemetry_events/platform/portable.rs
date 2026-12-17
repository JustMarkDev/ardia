use super::super::PrewarmRecord;
use super::Graphics;

pub fn running_image_uuid() -> Option<String> {
    None
}

pub(in crate::telemetry_events) fn thermal_state() -> Option<&'static str> {
    None
}

pub(in crate::telemetry_events) fn pressure_level() -> Option<i64> {
    None
}

pub(in crate::telemetry_events) fn chip() -> Option<String> {
    None
}

pub(in crate::telemetry_events) fn graphics() -> Option<Graphics> {
    None
}

pub(in crate::telemetry_events) fn update_prewarm() -> Option<PrewarmRecord> {
    None
}

pub(in crate::telemetry_events) fn cpu_and_wakeups() -> Option<(f64, f64)> {
    None
}
