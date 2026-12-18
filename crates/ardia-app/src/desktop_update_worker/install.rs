use super::super::UpdateWorker;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum WorkerActivity {
    #[default]
    Idle,
    Checking,
    Installing,
}

impl<R, I> UpdateWorker<R, I> {
    pub(crate) fn finish_install(&self) {
        let mut state = self.0.lock();
        if state.active == WorkerActivity::Installing {
            state.active = WorkerActivity::Idle;
        }
    }

    pub(crate) fn start(
        &self,
        thread: &'static str,
        failure: &'static str,
        run: impl FnOnce() + Send + 'static,
    ) -> bool
    where
        R: Send + 'static,
        I: Send + 'static,
    {
        self.start_install_with(failure, run, |job| {
            crate::counted::thread_under(thread, crate::counted::token(), job)
        })
    }

    pub(in crate::desktop_update_worker) fn start_install_with(
        &self,
        failure: &'static str,
        run: impl FnOnce() + Send + 'static,
        spawn: impl FnOnce(Box<dyn FnOnce() + Send>) -> std::io::Result<()>,
    ) -> bool
    where
        R: Send + 'static,
        I: Send + 'static,
    {
        {
            let mut state = self.0.lock();
            if state.active != WorkerActivity::Idle {
                return false;
            }
            state.active = WorkerActivity::Installing;
        }
        if let Err(problem) = spawn(Box::new(run)) {
            log::warn!("[updater] {failure}: {problem}");
            let mut state = self.0.lock();
            if state.active == WorkerActivity::Installing {
                state.active = WorkerActivity::Idle;
            }
            return false;
        }
        true
    }
}
