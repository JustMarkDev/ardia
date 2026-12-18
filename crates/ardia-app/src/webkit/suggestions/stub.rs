use ardia_state::TabId;

use super::dropdown::Row;
use crate::coordinator::AppCoordinator;

pub(super) fn close() {}

pub(super) fn frame_secure(_: &TabId, _: &str) -> bool {
    false
}

pub(super) fn state() -> (bool, bool) {
    (false, false)
}

pub(super) fn show(
    _: &AppCoordinator,
    _: &TabId,
    _: Vec<Row>,
    _: (f64, f64, f64, f64),
    _: fn(&AppCoordinator, &TabId, Row),
    _: fn(&TabId),
    _: fn(),
) -> Result<(), ()> {
    Ok(())
}

pub(super) fn key(_: &str, _: impl FnOnce(Row), _: impl FnOnce()) {}
