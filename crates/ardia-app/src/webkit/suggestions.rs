use ardia_state::TabId;

use crate::coordinator::AppCoordinator;
use ardia_webkit::dropdown::Row;

pub(crate) fn close() {}

pub(crate) fn frame_secure(_: &TabId, _: &str) -> bool {
    false
}

pub(crate) fn state() -> (bool, bool) {
    (false, false)
}

pub(crate) fn show(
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

pub(crate) fn key(_: &str, _: impl FnOnce(Row), _: impl FnOnce()) {}
