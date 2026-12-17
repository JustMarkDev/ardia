use crate::motion::Spring;
use crate::theme_look::LookMetrics;
use crate::tokens::ColorRoles;

mod slots;

pub use slots::{SLOT_COUNT, TokenSlot};

#[cfg(debug_assertions)]
mod live;

#[cfg(debug_assertions)]
#[inline(always)]
pub fn value(slot: TokenSlot) -> Option<f32> {
    live::with(|store| store.value(slot))
}

#[cfg(not(debug_assertions))]
#[inline(always)]
pub const fn value(_: TokenSlot) -> Option<f32> {
    None
}

#[inline(always)]
pub fn f32_or(slot: TokenSlot, default: f32) -> f32 {
    match value(slot) {
        Some(value) => value,
        None => default,
    }
}

#[inline(always)]
pub fn duration_ms_or(slot: TokenSlot, default_ms: u64) -> u64 {
    match value(slot) {
        Some(value) => value.round() as u64,
        None => default_ms,
    }
}

#[inline(always)]
pub fn spring_or(response_slot: TokenSlot, damping_slot: TokenSlot, default: Spring) -> Spring {
    match (value(response_slot), value(damping_slot)) {
        (None, None) => default,
        (response, damping) => Spring::new(
            response.map_or(default.response, f64::from),
            damping.map_or(default.damping_ratio, f64::from),
        ),
    }
}

#[inline(always)]
pub fn metrics_over(themed: Option<LookMetrics>) -> Option<LookMetrics> {
    let given = [
        value(TokenSlot::MetricsRowHeight),
        value(TokenSlot::MetricsRowGap),
        value(TokenSlot::MetricsPinnedHeight),
    ];
    if given.iter().all(Option::is_none) {
        return themed;
    }
    let base = themed.unwrap_or(LookMetrics {
        row_height: crate::theme_look::ROW_HEIGHT,
        row_gap: crate::theme_look::ROW_GAP,
        pinned_height: crate::theme_look::PINNED_HEIGHT,
    });
    Some(LookMetrics {
        row_height: given[0].unwrap_or(base.row_height),
        row_gap: given[1].unwrap_or(base.row_gap),
        pinned_height: given[2].unwrap_or(base.pinned_height),
    })
}

#[cfg(debug_assertions)]
pub fn apply_json(text: &str) -> Result<usize, String> {
    live::apply_json(text)
}

#[cfg(not(debug_assertions))]
pub fn apply_json(_: &str) -> Result<usize, String> {
    Err("dev tokens are only available in debug builds".to_owned())
}

#[cfg(debug_assertions)]
pub fn reset() {
    live::reset();
}

#[cfg(not(debug_assertions))]
#[inline(always)]
pub fn reset() {}

#[cfg(debug_assertions)]
pub fn snapshot_json() -> String {
    live::snapshot_json()
}

#[cfg(not(debug_assertions))]
pub fn snapshot_json() -> String {
    "{}".to_owned()
}

#[cfg(debug_assertions)]
#[inline(always)]
pub fn overlay_roles(roles: ColorRoles) -> ColorRoles {
    live::overlay_roles(roles)
}

#[cfg(not(debug_assertions))]
#[inline(always)]
pub fn overlay_roles(roles: ColorRoles) -> ColorRoles {
    roles
}

#[cfg(all(test, debug_assertions))]
#[path = "dev_tokens_tests.rs"]
mod tests;
