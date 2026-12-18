use super::{AppCoordinator, ControlError, Value, refused};

pub(super) fn menu_catalog(_: &AppCoordinator) -> Result<Vec<Value>, ControlError> {
    Err(refused(
        "This Ardia has no menu bar the ardia command can read.",
    ))
}
