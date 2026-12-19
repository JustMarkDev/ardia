use super::{AppCoordinator, GpuReading, WindowId};

pub(super) enum Hardware {}

pub(super) fn hardware(_pid: i32, _reading: GpuReading) -> Option<Hardware> {
    None
}

pub(super) struct ExitWatch;

impl ExitWatch {
    pub(super) fn new(pid: Hardware, _exited: impl Fn() + Send + Sync + 'static) -> Self {
        match pid {}
    }
}

pub(super) fn in_sight(app: &AppCoordinator, window: &WindowId) -> bool {
    app.engine_window(window).is_some()
}
