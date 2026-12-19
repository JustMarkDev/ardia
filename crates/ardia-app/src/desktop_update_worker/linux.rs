use parking_lot::Mutex;

use crate::desktop_update_worker::{UpdateWorker, WorkerState};

#[path = "install.rs"]
mod install;
pub(crate) use install::WorkerActivity;

pub(crate) type Install<I> = Option<I>;

impl<R, I> UpdateWorker<R, I> {
    pub(crate) fn state(&self) -> &Mutex<WorkerState<R, I>> {
        &self.0
    }
}
