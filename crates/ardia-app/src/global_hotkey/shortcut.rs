use crate::coordinator::AppCoordinator;
use crate::global_hotkey::search::HotKeyRole;

impl AppCoordinator {
    pub(crate) fn open_little_ardia_from_shortcut(&self, activation: Option<String>) {
        ardia_telemetry::counts::count("little_ardia_global_shortcut_opens");
        self.summon_little_ardia(None, "little_ardia_global_shortcut_behind", activation);
    }

    pub(crate) fn toggle_little_search_from_shortcut(&self, activation: Option<String>) {
        ardia_telemetry::counts::count("little_ardia_search_shortcut_presses");
        self.toggle_little_search(activation);
    }

    pub(crate) fn global_shortcut_pressed(&self, role: HotKeyRole, activation: Option<String>) {
        match role {
            HotKeyRole::Little => {
                log::info!("the Little Ardia shortcut was pressed in another app");
                self.open_little_ardia_from_shortcut(activation);
            }
            HotKeyRole::Search => {
                log::info!("the Search with Little Ardia shortcut was pressed");
                self.toggle_little_search_from_shortcut(activation);
            }
        }
    }
}
