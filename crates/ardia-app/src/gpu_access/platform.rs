use crate::coordinator::AppCoordinator;
use crate::gpu_access::GpuReading;
use ardia_state::WindowId;

pub(crate) enum Hardware {}

pub(crate) fn hardware(_pid: i32, _reading: GpuReading) -> Option<Hardware> {
    None
}

pub(crate) struct ExitWatch;

impl ExitWatch {
    pub(crate) fn new(pid: Hardware, _exited: impl Fn() + Send + Sync + 'static) -> Self {
        match pid {}
    }
}

pub(crate) fn in_sight(app: &AppCoordinator, window: &WindowId) -> bool {
    app.engine_window(window).is_some()
}
