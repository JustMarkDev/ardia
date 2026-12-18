use std::collections::VecDeque;

pub const REMEMBERED_APPS: usize = 16;

pub trait RunningApp {
    fn same(&self, other: &Self) -> bool;
    fn pid(&self) -> i32;
    fn regular(&self) -> bool;
}

pub fn other_process(pid: i32) -> bool {
    pid > 0 && pid as u32 != std::process::id()
}

#[derive(Debug)]
pub struct RecentApps<A> {
    newest_first: VecDeque<A>,
}

impl<A> Default for RecentApps<A> {
    fn default() -> Self {
        Self {
            newest_first: VecDeque::with_capacity(REMEMBERED_APPS),
        }
    }
}

impl<A: RunningApp> RecentApps<A> {
    pub fn activated(&mut self, app: A) {
        self.newest_first.retain(|seen| !seen.same(&app));
        self.newest_first.push_front(app);
        self.newest_first.truncate(REMEMBERED_APPS);
    }

    pub fn clear(&mut self) {
        self.newest_first.clear();
    }

    pub fn latest_other(&self) -> Option<&A> {
        self.newest_first
            .iter()
            .find(|app| other_process(app.pid()))
    }

    pub fn latest_other_regular(&self) -> Option<&A> {
        self.newest_first
            .iter()
            .find(|app| other_process(app.pid()) && app.regular())
    }
}

#[cfg(target_os = "macos")]
mod mac {
    use objc2::msg_send;
    use objc2::rc::Retained;
    use objc2::runtime::AnyObject;

    const REGULAR_POLICY: isize = 0;

    impl super::RunningApp for Retained<AnyObject> {
        fn same(&self, other: &Self) -> bool {
            Retained::as_ptr(self) == Retained::as_ptr(other)
        }

        fn pid(&self) -> i32 {
            unsafe { msg_send![&**self, processIdentifier] }
        }

        fn regular(&self) -> bool {
            let policy: isize = unsafe { msg_send![&**self, activationPolicy] };
            policy == REGULAR_POLICY
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::rc::Rc;

    use super::*;

    #[derive(Clone, Debug)]
    struct App {
        instance: u32,
        pid: i32,
        regular: bool,
        launch_services_reads: Rc<Cell<usize>>,
    }

    impl RunningApp for App {
        fn same(&self, other: &Self) -> bool {
            self.instance == other.instance
        }

        fn pid(&self) -> i32 {
            self.launch_services_reads
                .set(self.launch_services_reads.get() + 1);
            self.pid
        }

        fn regular(&self) -> bool {
            self.launch_services_reads
                .set(self.launch_services_reads.get() + 1);
            self.regular
        }
    }

    #[derive(Default)]
    struct System {
        launch_services_reads: Rc<Cell<usize>>,
        instances: Cell<u32>,
    }

    impl System {
        fn app(&self, pid: i32, regular: bool) -> App {
            self.instances.set(self.instances.get() + 1);
            App {
                instance: self.instances.get(),
                pid,
                regular,
                launch_services_reads: self.launch_services_reads.clone(),
            }
        }

        fn ardia(&self) -> App {
            self.app(std::process::id() as i32, true)
        }

        fn reads(&self) -> usize {
            self.launch_services_reads.get()
        }
    }

    fn other_pid(n: i32) -> i32 {
        let ardia = std::process::id() as i32;
        if n >= ardia { n + 1 } else { n }
    }

    #[test]
    fn switching_apps_never_reads_an_app_from_launch_services() {
        let system = System::default();
        let mut recent = RecentApps::default();
        let mail = system.app(other_pid(1), true);
        for n in 1..=200 {
            recent.activated(system.app(other_pid(n), n % 3 != 0));
            recent.activated(mail.clone());
            if n % 10 == 0 {
                recent.activated(system.ardia());
            }
        }
        recent.clear();
        assert_eq!(system.reads(), 0);
    }

    #[test]
    fn the_latest_regular_other_app_is_found_past_accessories_and_ardia() {
        let system = System::default();
        let mut recent = RecentApps::default();
        let mail = other_pid(100);
        let launcher = other_pid(200);
        recent.activated(system.app(mail, true));
        recent.activated(system.app(launcher, false));
        recent.activated(system.ardia());
        assert_eq!(recent.latest_other_regular().map(|app| app.pid), Some(mail));
        assert_eq!(recent.latest_other().map(|app| app.pid), Some(launcher));
    }

    #[test]
    fn a_reactivated_instance_moves_ahead_without_duplicates() {
        let system = System::default();
        let mut recent = RecentApps::default();
        let mail = system.app(other_pid(100), true);
        let notes = system.app(other_pid(200), true);
        recent.activated(mail.clone());
        recent.activated(notes);
        recent.activated(mail.clone());
        assert_eq!(recent.newest_first.len(), 2);
        assert_eq!(recent.latest_other().map(|app| app.pid), Some(mail.pid));
    }

    #[test]
    fn only_ardia_or_pidless_apps_leave_no_other_app() {
        let system = System::default();
        let mut recent = RecentApps::default();
        assert!(recent.latest_other().is_none());
        recent.activated(system.ardia());
        recent.activated(system.app(0, true));
        recent.activated(system.app(-1, true));
        assert!(recent.latest_other().is_none());
        assert!(recent.latest_other_regular().is_none());
        recent.activated(system.app(other_pid(5), true));
        recent.clear();
        assert!(recent.latest_other().is_none());
    }

    #[test]
    fn memory_stays_bounded() {
        let system = System::default();
        let mut recent = RecentApps::default();
        for n in 1..=(REMEMBERED_APPS as i32 * 4) {
            recent.activated(system.app(other_pid(n), false));
        }
        assert_eq!(recent.newest_first.len(), REMEMBERED_APPS);
        assert!(recent.latest_other_regular().is_none());
        assert_eq!(system.reads(), REMEMBERED_APPS * 2);
    }
}
