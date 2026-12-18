use parking_lot::Mutex;

use super::{UpdateWorker, WorkerState};

#[path = "install.rs"]
mod install;
pub(crate) use install::WorkerActivity;

pub(super) type Install<I> = Option<I>;

impl<R, I> UpdateWorker<R, I> {
    pub(crate) fn state(&self) -> &Mutex<WorkerState<R, I>> {
        &self.0
    }
}
