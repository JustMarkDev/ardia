use crate::relaunch::RelaunchTarget;
pub(crate) use crate::relaunch::unix::bundle::bundle_of as program;
use std::io::PipeReader;
use std::path::Path;
use std::process::Command;

pub(crate) fn available(path: &Path) -> bool {
    path.extension().is_some_and(|ext| ext == "app") && path.is_dir()
}

impl RelaunchTarget {
    pub(crate) fn waiter(&self, lifeline: PipeReader) -> Command {
        self.open_waiter(lifeline)
    }
}
