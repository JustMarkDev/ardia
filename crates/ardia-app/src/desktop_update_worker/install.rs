use crate::desktop_update_worker::UpdateWorker;
use crate::updater::lifecycle::Gate;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum WorkerActivity {
    #[default]
    Idle,
    Checking,
    Installing,
}

impl Gate {
    fn admit_install(&mut self) -> bool {
        let admitted = self.active == WorkerActivity::Idle;
        if admitted {
            self.active = WorkerActivity::Installing;
        }
        admitted
    }

    fn settle_install(&mut self) {
        if self.active == WorkerActivity::Installing {
            self.active = WorkerActivity::Idle;
        }
    }
}

impl<R> UpdateWorker<R> {
    pub(crate) fn finish_install(&self) {
        self.0.lock().gate.settle_install();
    }

    pub(crate) fn start(
        &self,
        thread: &'static str,
        failure: &'static str,
        run: impl FnOnce() + Send + 'static,
    ) -> bool
    where
        R: Send + 'static,
    {
        self.start_install_with(failure, run, |job| {
            crate::counted::thread_under(thread, crate::counted::token(), job)
        })
    }

    pub(crate) fn start_install_with(
        &self,
        failure: &'static str,
        run: impl FnOnce() + Send + 'static,
        spawn: impl FnOnce(Box<dyn FnOnce() + Send>) -> std::io::Result<()>,
    ) -> bool
    where
        R: Send + 'static,
    {
        if !self.0.lock().gate.admit_install() {
            return false;
        }
        if let Err(problem) = spawn(Box::new(run)) {
            log::warn!("[updater] {failure}: {problem}");
            self.0.lock().gate.settle_install();
            return false;
        }
        true
    }
}

#[cfg(test)]
#[test]
fn every_install_and_check_interleaving_ends_idle() {
    for code in 0..5u32.pow(5) {
        let mut gate = Gate::default();
        let mut rest = code;
        for _ in 0..5 {
            let before = gate;
            match rest % 5 {
                0 => {
                    let admitted = gate.admit_install();
                    assert_eq!(admitted, before.active == WorkerActivity::Idle);
                    assert_eq!(gate.session, before.session);
                }
                1 => {
                    gate.settle_install();
                    assert_ne!(gate.active, WorkerActivity::Installing);
                    assert_eq!(gate.session, before.session);
                }
                2 => {
                    let admitted = gate.admit_check();
                    assert_eq!(admitted.is_some(), before.active == WorkerActivity::Idle);
                }
                3 => {
                    gate.settle_check(gate.session);
                    assert_ne!(gate.active, WorkerActivity::Checking);
                }
                _ => {
                    gate.unspawned_check(gate.session);
                    assert_ne!(gate.active, WorkerActivity::Checking);
                }
            }
            if before.active == WorkerActivity::Checking {
                assert_ne!(gate.active, WorkerActivity::Installing);
            }
            if before.active == WorkerActivity::Installing {
                assert_ne!(gate.active, WorkerActivity::Checking);
            }
            rest /= 5;
        }
        gate.settle_check(gate.session);
        gate.settle_install();
        assert_eq!(gate.active, WorkerActivity::Idle);
    }
}
