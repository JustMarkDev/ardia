use crate::coordinator::AppCoordinator;

impl AppCoordinator {
    pub(crate) fn open_little_ardia_from_shortcut(&self) {
        ardia_telemetry::counts::count("little_ardia_global_shortcut_opens");
        self.summon_little_ardia(None, "little_ardia_global_shortcut_behind");
    }
}
