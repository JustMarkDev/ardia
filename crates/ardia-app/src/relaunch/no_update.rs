pub(crate) fn take_update(_: bool) -> Option<crate::relaunch::RelaunchTarget> {
    None
}

#[cfg(any(test, windows))]
#[derive(Default)]
pub(crate) struct UpdateFlags;

#[cfg(any(test, windows))]
pub(crate) fn update_flags(_: &crate::coordinator::CoordinatorConfig) -> UpdateFlags {
    UpdateFlags
}
